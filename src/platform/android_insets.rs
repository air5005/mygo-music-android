use eframe::egui::{SafeAreaInsets, epaint::MarginF32};

// Window metrics include the bars, but older devices may already lay the native
// surface out inside the bars. Convert only the part that overlaps the surface.
fn surface_insets(
    window: [i32; 2],
    surface: [i32; 2],
    content_origin: [i32; 2],
    [left, top, right, bottom]: [i32; 4],
    pixels_per_point: f32,
) -> Option<SafeAreaInsets> {
    if !pixels_per_point.is_finite()
        || pixels_per_point <= 0.0
        || window.into_iter().chain(surface).any(|edge| edge <= 0)
    {
        return None;
    }

    let residual = |window: i32, surface: i32, start: i32, leading: i32, trailing: i32| {
        let start = start.clamp(0, (window - surface).max(0));
        let leading = leading.saturating_sub(start).clamp(0, surface);
        let trailing = (start + surface).saturating_sub(window - trailing.max(0));
        (leading, trailing.clamp(0, surface - leading))
    };
    let (left, right) = residual(window[0], surface[0], content_origin[0], left, right);
    let (top, bottom) = residual(window[1], surface[1], content_origin[1], top, bottom);

    Some(SafeAreaInsets(MarginF32 {
        left: left as f32 / pixels_per_point,
        top: top as f32 / pixels_per_point,
        right: right as f32 / pixels_per_point,
        bottom: bottom as f32 / pixels_per_point,
    }))
}

#[cfg(target_os = "android")]
pub(crate) use android::AndroidInsetsApp;

#[cfg(target_os = "android")]
mod android {
    use std::time::Duration;

    use anyhow::Result;
    use eframe::egui;
    use jni::objects::{JObject, JValue};
    use jni::{JNIEnv, JavaVM};
    use winit::platform::android::activity::AndroidApp;

    use super::surface_insets;

    pub(crate) struct AndroidInsetsApp<A> {
        inner: A,
        activity: AndroidApp,
        retries: u8,
    }

    impl<A> AndroidInsetsApp<A> {
        pub(crate) fn new(inner: A, activity: AndroidApp) -> Self {
            Self {
                inner,
                activity,
                retries: 0,
            }
        }
    }

    impl<A: eframe::App> eframe::App for AndroidInsetsApp<A> {
        fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
            self.inner.raw_input_hook(ctx, input);
            let Some(scale) = input.viewport().native_pixels_per_point else {
                return;
            };
            let Some(surface) = self.activity.native_window() else {
                return;
            };
            let origin = self.activity.content_rect();
            let measured = window_geometry(&self.activity).map(|geometry| {
                geometry.and_then(|(window, insets)| {
                    surface_insets(
                        window,
                        [surface.width(), surface.height()],
                        [origin.left, origin.top],
                        insets,
                        scale * ctx.zoom_factor(),
                    )
                })
            });
            if let Ok(Some(insets)) = measured {
                input.safe_area_insets = Some(insets);
                self.retries = 0;
            } else if self.retries < 5 {
                if self.retries == 0
                    && let Err(error) = measured
                {
                    log::warn!("Could not read Android window insets: {error}");
                }
                // WindowInsets can arrive after the first Surface frame.
                self.retries += 1;
                ctx.request_repaint_after(Duration::from_millis(40));
            }
        }

        fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
            self.inner.update(ctx, frame);
        }

        fn save(&mut self, storage: &mut dyn eframe::Storage) {
            self.inner.save(storage);
        }

        fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
            self.inner.on_exit(gl);
        }

        fn auto_save_interval(&self) -> Duration {
            self.inner.auto_save_interval()
        }

        fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
            self.inner.clear_color(visuals)
        }

        fn persist_egui_memory(&self) -> bool {
            self.inner.persist_egui_memory()
        }
    }

    fn window_geometry(app: &AndroidApp) -> Result<Option<([i32; 2], [i32; 4])>> {
        // SAFETY: AndroidApp retains the VM and global Activity reference while sampled.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast())? };
        let mut env = vm.attach_current_thread_permanently()?;
        let result = env.with_local_frame(24, |env| {
            // SAFETY: This borrows the Activity's existing global reference.
            let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
            let sdk = env
                .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?
                .i()?;
            if sdk < 30 {
                return legacy_geometry(env, &activity, sdk);
            }

            let manager = env
                .call_method(
                    &activity,
                    "getWindowManager",
                    "()Landroid/view/WindowManager;",
                    &[],
                )?
                .l()?;
            let metrics = env
                .call_method(
                    manager,
                    "getCurrentWindowMetrics",
                    "()Landroid/view/WindowMetrics;",
                    &[],
                )?
                .l()?;
            let bounds = env
                .call_method(&metrics, "getBounds", "()Landroid/graphics/Rect;", &[])?
                .l()?;
            let window = [
                call_int(env, &bounds, "width")?,
                call_int(env, &bounds, "height")?,
            ];
            let insets = env
                .call_method(
                    metrics,
                    "getWindowInsets",
                    "()Landroid/view/WindowInsets;",
                    &[],
                )?
                .l()?;
            let types = "android/view/WindowInsets$Type";
            let bars = env
                .call_static_method(types, "systemBars", "()I", &[])?
                .i()?;
            let cutout = env
                .call_static_method(types, "displayCutout", "()I", &[])?
                .i()?;
            let edges = env
                .call_method(
                    insets,
                    "getInsets",
                    "(I)Landroid/graphics/Insets;",
                    &[JValue::Int(bars | cutout)],
                )?
                .l()?;
            let mut pixels = [0; 4];
            for (edge, field) in pixels.iter_mut().zip(["left", "top", "right", "bottom"]) {
                *edge = env.get_field(&edges, field, "I")?.i()?;
            }
            Ok(Some((window, pixels)))
        });
        if env.exception_check()? {
            env.exception_clear()?;
        }
        result
    }

    fn legacy_geometry(
        env: &mut JNIEnv<'_>,
        activity: &JObject<'_>,
        sdk: i32,
    ) -> Result<Option<([i32; 2], [i32; 4])>> {
        let window = env
            .call_method(activity, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        let decor = env
            .call_method(window, "getDecorView", "()Landroid/view/View;", &[])?
            .l()?;
        let window = [
            call_int(env, &decor, "getWidth")?,
            call_int(env, &decor, "getHeight")?,
        ];
        let insets = env
            .call_method(
                decor,
                "getRootWindowInsets",
                "()Landroid/view/WindowInsets;",
                &[],
            )?
            .l()?;
        if insets.is_null() || window.into_iter().any(|size| size <= 0) {
            return Ok(None);
        }
        let mut pixels = [0; 4];
        for (edge, method) in pixels.iter_mut().zip([
            "getSystemWindowInsetLeft",
            "getSystemWindowInsetTop",
            "getSystemWindowInsetRight",
            "getSystemWindowInsetBottom",
        ]) {
            *edge = call_int(env, &insets, method)?;
        }
        if sdk >= 28 {
            let cutout = env
                .call_method(
                    insets,
                    "getDisplayCutout",
                    "()Landroid/view/DisplayCutout;",
                    &[],
                )?
                .l()?;
            if !cutout.is_null() {
                for (edge, method) in pixels.iter_mut().zip([
                    "getSafeInsetLeft",
                    "getSafeInsetTop",
                    "getSafeInsetRight",
                    "getSafeInsetBottom",
                ]) {
                    *edge = (*edge).max(call_int(env, &cutout, method)?);
                }
            }
        }
        Ok(Some((window, pixels)))
    }

    fn call_int(env: &mut JNIEnv<'_>, object: &JObject<'_>, method: &str) -> Result<i32> {
        Ok(env.call_method(object, method, "()I", &[])?.i()?)
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    use super::*;

    #[test]
    fn toolbar_clears_the_android_status_bar() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(360.0, 720.0),
            )),
            safe_area_insets: surface_insets(
                [1080, 2160],
                [1080, 2160],
                [0, 96],
                [0, 96, 0, 60],
                3.0,
            ),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            let panel = egui::TopBottomPanel::top("toolbar").show(ctx, |ui| ui.label("Settings"));
            assert_eq!(panel.response.rect.top(), 32.0);
            assert_eq!(ctx.content_rect().bottom(), 700.0);
        });
    }

    #[test]
    fn already_fitted_surface_does_not_double_inset() {
        let margin =
            surface_insets([1080, 2160], [1080, 2004], [0, 96], [0, 96, 0, 60], 3.0).unwrap();
        assert_eq!(margin, SafeAreaInsets::default());
    }

    #[test]
    fn landscape_only_insets_the_side_still_covering_the_surface() {
        let margin =
            surface_insets([2400, 1080], [2304, 1080], [96, 0], [96, 0, 120, 0], 2.5).unwrap();
        assert_eq!(margin.0.left, 0.0);
        assert_eq!(margin.0.right, 48.0);
    }
}
