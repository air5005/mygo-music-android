mod app;
mod audio;
mod authorization;
mod license_store;
mod model;
mod platform;
mod provider;
mod update;

#[cfg(target_os = "windows")]
pub fn handle_update_command() -> anyhow::Result<bool> {
    update::windows::handle_command()
}

#[cfg(not(target_os = "android"))]
use eframe::egui;

#[cfg(not(target_os = "android"))]
pub fn run() -> eframe::Result {
    open(
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1110.0, 748.0])
                .with_min_inner_size([360.0, 480.0])
                .with_app_id("io.github.air5005.mygomusic.rust"),
            ..Default::default()
        },
        platform::Platform::default(),
    )
}

#[cfg(not(target_os = "android"))]
fn open(options: eframe::NativeOptions, platform: platform::Platform) -> eframe::Result {
    eframe::run_native(
        platform::APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(app::MusicApp::new(cc, platform)?))),
    )
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info),
    );
    let platform = platform::Platform::android(app.clone());
    let options = eframe::NativeOptions {
        android_app: Some(app.clone()),
        ..Default::default()
    };
    let result = eframe::run_native(
        platform::APP_NAME,
        options,
        Box::new(move |cc| {
            let inner = app::MusicApp::new(cc, platform)?;
            Ok(Box::new(platform::AndroidInsetsApp::new(inner, app)))
        }),
    );
    if let Err(error) = result {
        log::error!("Unable to launch MyGo Music Rust: {error}");
    }
}
