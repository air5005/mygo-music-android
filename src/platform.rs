use std::path::{Path, PathBuf};

use eframe::egui;

#[cfg(any(target_os = "android", test))]
mod android_insets;
#[cfg(target_os = "android")]
mod android_license;
#[cfg(target_os = "android")]
mod android_update;

#[cfg(target_os = "android")]
pub(crate) use android_insets::AndroidInsetsApp;
#[cfg(target_os = "windows")]
mod windows_license;

#[cfg(target_os = "android")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AndroidInstallOutcome {
    PermissionRequested,
    InstallerOpened,
}

pub(crate) const APP_NAME: &str = "imusic";

pub(crate) fn install_fonts(ctx: &egui::Context) {
    #[cfg(target_os = "windows")]
    let candidates = {
        let dir = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("Fonts");
        [dir.join("msyh.ttc"), dir.join("simhei.ttf")]
    };
    #[cfg(target_os = "android")]
    let candidates = [
        PathBuf::from("/system/fonts/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/system/fonts/NotoSansSC-Regular.otf"),
        PathBuf::from("/system/fonts/NotoSansHans-Regular.otf"),
    ];
    #[cfg(not(any(target_os = "windows", target_os = "android")))]
    let candidates = [PathBuf::from(
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    )];

    let Some(font) = candidates.iter().find_map(|path| std::fs::read(path).ok()) else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("system-cjk".into(), egui::FontData::from_owned(font).into());
    for family in fonts.families.values_mut() {
        family.push("system-cjk".into());
    }
    ctx.set_fonts(fonts);
}

#[derive(Clone, Default)]
pub(crate) struct Platform {
    #[cfg(target_os = "android")]
    app: Option<winit::platform::android::activity::AndroidApp>,
}

impl Platform {
    pub(crate) fn protect_source(&self, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        #[cfg(target_os = "windows")]
        return windows_license::protect(bytes);
        #[cfg(target_os = "android")]
        return android_license::protect_source(self.android_app()?, bytes);
        #[cfg(not(any(target_os = "windows", target_os = "android")))]
        {
            let _ = bytes;
            anyhow::bail!("此平台没有音源账户密钥库")
        }
    }

    pub(crate) fn unprotect_source(&self, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        #[cfg(target_os = "windows")]
        return windows_license::unprotect(bytes);
        #[cfg(target_os = "android")]
        return android_license::unprotect_source(self.android_app()?, bytes);
        #[cfg(not(any(target_os = "windows", target_os = "android")))]
        {
            let _ = bytes;
            anyhow::bail!("此平台没有音源账户密钥库")
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn protect_installation(&self, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        windows_license::protect(bytes)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn unprotect_installation(&self, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        windows_license::unprotect(bytes)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn protect_license(&self, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        windows_license::protect(bytes)
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn unprotect_license(&self, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        windows_license::unprotect(bytes)
    }

    #[cfg(target_os = "android")]
    pub(crate) fn android(app: winit::platform::android::activity::AndroidApp) -> Self {
        Self { app: Some(app) }
    }

    #[cfg(target_os = "android")]
    pub(crate) fn protect_license(&self, data: &[u8]) -> anyhow::Result<Vec<u8>> {
        android_license::protect(self.android_app()?, data)
    }

    #[cfg(target_os = "android")]
    pub(crate) fn unprotect_license(&self, ciphertext: &[u8]) -> anyhow::Result<Vec<u8>> {
        android_license::unprotect(self.android_app()?, ciphertext)
    }

    #[cfg(target_os = "android")]
    pub(crate) fn protect_installation(&self, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        android_license::protect_installation(self.android_app()?, bytes)
    }

    #[cfg(target_os = "android")]
    pub(crate) fn unprotect_installation(&self, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        android_license::unprotect_installation(self.android_app()?, bytes)
    }

    #[cfg(target_os = "android")]
    pub(crate) fn is_television(&self) -> anyhow::Result<bool> {
        android_license::is_television(self.android_app()?)
    }

    #[cfg(target_os = "android")]
    pub(crate) fn forget_license_key(&self) -> anyhow::Result<()> {
        android_license::forget(self.android_app()?)
    }

    #[cfg(target_os = "android")]
    pub(crate) fn installed_build(&self) -> anyhow::Result<i64> {
        android_license::installed_build(self.android_app()?)
    }

    #[cfg(target_os = "android")]
    fn android_app(&self) -> anyhow::Result<&winit::platform::android::activity::AndroidApp> {
        self.app
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Android activity unavailable"))
    }

    #[cfg(target_os = "android")]
    pub(crate) fn install_apk(
        &self,
        apk: &Path,
        expected_version: &str,
        expected_sha256: &[u8; 32],
        expected_build: Option<u64>,
    ) -> anyhow::Result<AndroidInstallOutcome> {
        android_update::install(
            self.android_app()?,
            apk,
            expected_version,
            expected_sha256,
            expected_build,
        )
    }

    pub(crate) fn data_dir(&self) -> anyhow::Result<PathBuf> {
        #[cfg(target_os = "android")]
        return self
            .app
            .as_ref()
            .and_then(|app| app.internal_data_path())
            .ok_or_else(|| anyhow::anyhow!("Android app data directory is unavailable"));

        #[cfg(not(target_os = "android"))]
        Ok(std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_DATA_HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(std::env::temp_dir)
                    .join(".local")
                    .join("share")
            })
            .join("MyGo Music Rust"))
    }

    pub(crate) fn import(&self, folder: bool, data_dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
        let _ = data_dir;
        #[cfg(target_os = "windows")]
        {
            let dialog = rfd::FileDialog::new().set_title("Import music");
            Ok(if folder {
                dialog.pick_folders()
            } else {
                dialog
                    .add_filter("Audio", &["mp3", "flac", "ogg", "wav", "m4a", "aac"])
                    .pick_files()
            }
            .unwrap_or_default())
        }
        #[cfg(target_os = "android")]
        {
            let _ = folder;
            android::media_files(
                self.app
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("Android activity unavailable"))?,
                data_dir,
            )
        }
        #[cfg(not(any(target_os = "windows", target_os = "android")))]
        {
            let _ = folder;
            anyhow::bail!("Enter a local path to import music on this platform");
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use std::fs::File;
    use std::os::fd::{FromRawFd, OwnedFd};

    use anyhow::{Context, Result, bail};
    use jni::objects::{JObject, JString, JValue};
    use jni::{JNIEnv, JavaVM};
    use winit::platform::android::activity::AndroidApp;

    use super::{Path, PathBuf};

    pub(super) fn media_files(app: &AndroidApp, data_dir: &Path) -> Result<Vec<PathBuf>> {
        // SAFETY: AndroidApp holds the live Java VM and Activity for the entire call.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast())? };
        let mut env = vm.attach_current_thread()?;
        let result = env.with_local_frame(128, |env| {
            // SAFETY: The native activity owns this global reference. It is borrowed here.
            let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
            require_media_permission(env, &activity)?;
            query_media(env, &activity, data_dir)
        });
        if env.exception_check().unwrap_or(false) {
            env.exception_clear()
                .context("Could not clear Android media exception")?;
        }
        result
    }

    fn require_media_permission(env: &mut JNIEnv<'_>, activity: &JObject<'_>) -> Result<()> {
        let sdk = env
            .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?
            .i()?;
        let permission = env.new_string(if sdk >= 33 {
            "android.permission.READ_MEDIA_AUDIO"
        } else {
            "android.permission.READ_EXTERNAL_STORAGE"
        })?;
        let granted = env
            .call_method(
                activity,
                "checkSelfPermission",
                "(Ljava/lang/String;)I",
                &[JValue::Object(permission.as_ref())],
            )?
            .i()?;
        if granted == 0 {
            return Ok(());
        }
        let permissions = env.new_object_array(1, "java/lang/String", &permission)?;
        env.call_method(
            activity,
            "requestPermissions",
            "([Ljava/lang/String;I)V",
            &[JValue::Object(permissions.as_ref()), JValue::Int(41)],
        )?;
        bail!("Allow access to music in the Android permission dialog, then select Import again.");
    }

    fn query_media(
        env: &mut JNIEnv<'_>,
        activity: &JObject<'_>,
        data_dir: &Path,
    ) -> Result<Vec<PathBuf>> {
        let resolver = env
            .call_method(
                activity,
                "getContentResolver",
                "()Landroid/content/ContentResolver;",
                &[],
            )?
            .l()?;
        let uri = env
            .get_static_field(
                "android/provider/MediaStore$Audio$Media",
                "EXTERNAL_CONTENT_URI",
                "Landroid/net/Uri;",
            )?
            .l()?;
        let projection = env.new_object_array(3, "java/lang/String", JObject::null())?;
        for (index, field) in ["_id", "_data", "_display_name"].into_iter().enumerate() {
            let field = env.new_string(field)?;
            env.set_object_array_element(&projection, index as i32, field)?;
        }
        let cursor = env.call_method(&resolver, "query",
            "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;",
            &[JValue::Object(&uri), JValue::Object(projection.as_ref()), JValue::Object(&JObject::null()),
                JValue::Object(&JObject::null()), JValue::Object(&JObject::null())])?.l()?;
        if cursor.is_null() {
            bail!("The Android media library is unavailable");
        }
        let result = (|| -> Result<Vec<PathBuf>> {
            let mut paths = vec![];
            let mut failed = 0;
            while env.call_method(&cursor, "moveToNext", "()Z", &[])?.z()? {
                let path = env.with_local_frame(16, |env| -> Result<Option<PathBuf>> {
                    let path = cursor_string(env, &cursor, 1)?;
                    if !path.is_empty() && File::open(&path).is_ok() {
                        return Ok(Some(path.into()));
                    }
                    let id = env
                        .call_method(&cursor, "getLong", "(I)J", &[JValue::Int(0)])?
                        .j()?;
                    let name = cursor_string(env, &cursor, 2)?;
                    match copy_content(env, &resolver, &uri, id, &name, data_dir) {
                        Ok(path) => Ok(Some(path)),
                        Err(_) => {
                            if env.exception_check()? {
                                env.exception_clear()?;
                            }
                            failed += 1;
                            Ok(None)
                        }
                    }
                })?;
                paths.extend(path);
            }
            if paths.is_empty() && failed > 0 {
                bail!("Android found {failed} music files, but could not open their contents");
            }
            Ok(paths)
        })();
        if env.exception_check()? {
            env.exception_clear()?;
        }
        let _ = env.call_method(&cursor, "close", "()V", &[]);
        result
    }

    fn cursor_string(env: &mut JNIEnv<'_>, cursor: &JObject<'_>, column: i32) -> Result<String> {
        let value = env
            .call_method(
                cursor,
                "getString",
                "(I)Ljava/lang/String;",
                &[JValue::Int(column)],
            )?
            .l()?;
        if value.is_null() {
            return Ok(String::new());
        }
        Ok(env.get_string(&JString::from(value))?.into())
    }

    fn copy_content(
        env: &mut JNIEnv<'_>,
        resolver: &JObject<'_>,
        base: &JObject<'_>,
        id: i64,
        name: &str,
        data_dir: &Path,
    ) -> Result<PathBuf> {
        let name = Path::new(name)
            .file_name()
            .context("Audio file has no name")?;
        let dir = data_dir.join("imported").join(id.to_string());
        let path = dir.join(name);
        if path.is_file() {
            return Ok(path);
        }
        let uri = env
            .call_static_method(
                "android/content/ContentUris",
                "withAppendedId",
                "(Landroid/net/Uri;J)Landroid/net/Uri;",
                &[JValue::Object(base), JValue::Long(id)],
            )?
            .l()?;
        let mode = env.new_string("r")?;
        let descriptor = env
            .call_method(
                resolver,
                "openFileDescriptor",
                "(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;",
                &[JValue::Object(&uri), JValue::Object(mode.as_ref())],
            )?
            .l()?;
        if descriptor.is_null() {
            bail!("Android content provider returned no file descriptor");
        }
        let fd = env.call_method(&descriptor, "detachFd", "()I", &[])?.i()?;
        if fd < 0 {
            bail!("Android content provider returned an invalid file descriptor");
        }
        // SAFETY: detachFd transferred ownership of a valid descriptor to this caller.
        let mut source = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        std::fs::create_dir_all(&dir)?;
        let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
        std::io::copy(&mut source, &mut temporary)?;
        temporary.persist(&path)?;
        Ok(path)
    }
}
