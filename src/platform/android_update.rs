use std::collections::BTreeSet;
use std::fs::File;
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use jni::objects::{JByteArray, JObject, JObjectArray, JString, JValue};
use jni::{JNIEnv, JavaVM};
use sha2::{Digest, Sha256};
use winit::platform::android::activity::AndroidApp;

use super::AndroidInstallOutcome;

const APK_MIME: &str = "application/vnd.android.package-archive";
const GET_SIGNATURES: i32 = 0x40;
const GET_SIGNING_CERTIFICATES: i32 = 0x0800_0000;
const MATCH_SYSTEM_DEFAULT: i32 = 0x0011_0000;

pub(super) fn install(
    app: &AndroidApp,
    path: &Path,
    expected_version: &str,
    expected_sha256: &[u8; 32],
    expected_build: Option<u64>,
) -> Result<AndroidInstallOutcome> {
    let data = app
        .internal_data_path()
        .context("Android 应用目录不可用")?
        .canonicalize()?;
    let apk = path.canonicalize().context("更新安装包不存在")?;
    ensure!(
        apk.starts_with(&data) && apk.is_file(),
        "更新安装包不在应用私有目录"
    );
    ensure!(
        digest(File::open(&apk)?)? == *expected_sha256,
        "更新 APK 的 SHA-256 校验失败"
    );
    let version = expected_version
        .strip_prefix('v')
        .unwrap_or(expected_version);
    ensure!(
        !version.is_empty()
            && version.len() <= 64
            && version
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+')),
        "无效的更新版本号"
    );

    // SAFETY: AndroidApp retains ownership of the Java VM and the Activity throughout this call.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast())? };
    let mut env = vm.attach_current_thread()?;
    let result = env.with_local_frame(100, |env| {
        // SAFETY: This borrows the native activity's global reference for the local frame.
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        let sdk = env
            .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?
            .i()?;
        let manager = env
            .call_method(
                &activity,
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            )?
            .l()?;
        let package = env
            .call_method(&activity, "getPackageName", "()Ljava/lang/String;", &[])?
            .l()?;
        validate_apk(env, &manager, &package, sdk, &apk, version, expected_build)?;
        let allowed = env
            .call_method(&manager, "canRequestPackageInstalls", "()Z", &[])?
            .z()?;
        if !allowed {
            open_install_settings(env, &activity, &package)
                .context("请在系统设置中允许 MyGo Music Rust 安装未知应用，再返回重试")?;
            return Ok(AndroidInstallOutcome::PermissionRequested);
        }

        let title = format!("MyGo Music Rust {version}.apk");
        if sdk >= 29 {
            install_from_media_store(env, &activity, &manager, &apk, &title, expected_sha256)?;
        } else {
            install_from_download_manager(env, &activity, &manager, &apk, &title, expected_sha256)?;
        }
        Ok(AndroidInstallOutcome::InstallerOpened)
    });
    clear_pending_exception(&mut env);
    result
}

fn validate_apk(
    env: &mut JNIEnv<'_>,
    manager: &JObject<'_>,
    package: &JObject<'_>,
    sdk: i32,
    apk: &Path,
    expected_version: &str,
    expected_build: Option<u64>,
) -> Result<()> {
    let path = env.new_string(apk.to_str().context("更新安装包路径编码无效")?)?;
    let flags = if sdk >= 28 {
        GET_SIGNING_CERTIFICATES
    } else {
        GET_SIGNATURES
    };
    // API 28 may also need GET_SIGNATURES to collect signing data for an archive.
    let candidate = env
        .call_method(
            manager,
            "getPackageArchiveInfo",
            "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
            &[
                JValue::Object(path.as_ref()),
                JValue::Int(flags | GET_SIGNATURES),
            ],
        )?
        .l()?;
    ensure!(!candidate.is_null(), "无法读取更新 APK 的包信息或签名");
    let candidate_package = env
        .get_field(&candidate, "packageName", "Ljava/lang/String;")?
        .l()?;
    let installed_package = env.new_local_ref(package)?;
    ensure!(
        java_string(env, candidate_package)? == java_string(env, installed_package)?,
        "更新 APK 的包名和当前应用不同"
    );
    let name = env
        .get_field(&candidate, "versionName", "Ljava/lang/String;")?
        .l()?;
    ensure!(
        java_string(env, name)? == expected_version,
        "APK 版本名称与发布版本不匹配"
    );
    let installed = env
        .call_method(
            manager,
            "getPackageInfo",
            "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
            &[JValue::Object(package), JValue::Int(flags)],
        )?
        .l()?;
    let next = version_code(env, &candidate, sdk)?;
    let current = version_code(env, &installed, sdk)?;
    ensure!(
        next > current,
        "APK 版本号 {next} 必须高于已安装的 {current}"
    );
    if let Some(build) = expected_build {
        ensure!(
            u64::try_from(next).ok() == Some(build),
            "APK 版本号与已授权的版本号 {build} 不匹配"
        );
    }
    ensure!(
        apk_signers(env, &candidate, sdk)? == apk_signers(env, &installed, sdk)?,
        "更新 APK 与当前应用的签名不同，无法保留数据覆盖安装"
    );
    Ok(())
}

fn version_code(env: &mut JNIEnv<'_>, info: &JObject<'_>, sdk: i32) -> Result<i64> {
    if sdk >= 28 {
        Ok(env
            .call_method(info, "getLongVersionCode", "()J", &[])?
            .j()?)
    } else {
        Ok(i64::from(env.get_field(info, "versionCode", "I")?.i()?))
    }
}

fn apk_signers(env: &mut JNIEnv<'_>, info: &JObject<'_>, sdk: i32) -> Result<BTreeSet<[u8; 32]>> {
    let signatures = if sdk >= 28 {
        let signing = env
            .get_field(info, "signingInfo", "Landroid/content/pm/SigningInfo;")?
            .l()?;
        ensure!(!signing.is_null(), "APK 未返回有效的签名信息");
        env.call_method(
            &signing,
            "getApkContentsSigners",
            "()[Landroid/content/pm/Signature;",
            &[],
        )?
        .l()?
    } else {
        env.get_field(info, "signatures", "[Landroid/content/pm/Signature;")?
            .l()?
    };
    ensure!(!signatures.is_null(), "APK 未返回有效的签名");
    let signatures = JObjectArray::from(signatures);
    let count = env.get_array_length(&signatures)?;
    ensure!(count > 0, "APK 未返回有效的签名");
    (0..count)
        .map(|position| {
            env.with_local_frame(8, |env| -> Result<[u8; 32]> {
                let signer = env.get_object_array_element(&signatures, position)?;
                let cert = env.call_method(&signer, "toByteArray", "()[B", &[])?.l()?;
                Ok(Sha256::digest(env.convert_byte_array(JByteArray::from(cert))?).into())
            })
        })
        .collect()
}

fn open_install_settings(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    package: &JObject<'_>,
) -> Result<()> {
    let scheme = env.new_string("package")?;
    let uri = env
        .call_static_method(
            "android/net/Uri",
            "fromParts",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Landroid/net/Uri;",
            &[
                JValue::Object(scheme.as_ref()),
                JValue::Object(package),
                JValue::Object(&JObject::null()),
            ],
        )?
        .l()?;
    let settings = intent(env, "android.settings.MANAGE_UNKNOWN_APP_SOURCES", &uri)?;
    start_activity(env, activity, &settings)
}

fn install_from_media_store(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    manager: &JObject<'_>,
    apk: &Path,
    title: &str,
    expected_sha256: &[u8; 32],
) -> Result<()> {
    let resolver = env
        .call_method(
            activity,
            "getContentResolver",
            "()Landroid/content/ContentResolver;",
            &[],
        )?
        .l()?;
    let downloads = env
        .get_static_field(
            "android/provider/MediaStore$Downloads",
            "EXTERNAL_CONTENT_URI",
            "Landroid/net/Uri;",
        )?
        .l()?;
    let fields = env.new_object("android/content/ContentValues", "()V", &[])?;
    for (name, value) in [
        ("_display_name", title),
        ("mime_type", APK_MIME),
        ("relative_path", "Download/MyGo Music Rust/"),
    ] {
        let name = env.new_string(name)?;
        let value = env.new_string(value)?;
        env.call_method(
            &fields,
            "put",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[
                JValue::Object(name.as_ref()),
                JValue::Object(value.as_ref()),
            ],
        )?;
    }
    set_pending(env, &fields, 1)?;
    let uri = env
        .call_method(
            &resolver,
            "insert",
            "(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;",
            &[JValue::Object(&downloads), JValue::Object(&fields)],
        )?
        .l()?;
    ensure!(!uri.is_null(), "系统下载目录无法暂存更新 APK");
    let result = (|| -> Result<()> {
        let source = File::open(apk)?;
        copy_apk(source, content_file(env, &resolver, &uri, "w")?)?;
        ensure!(
            digest(content_file(env, &resolver, &uri, "r")?)? == *expected_sha256,
            "系统暂存的 APK 完整性校验失败"
        );
        let publish = env.new_object("android/content/ContentValues", "()V", &[])?;
        set_pending(env, &publish, 0)?;
        let updated = env.call_method(&resolver, "update", "(Landroid/net/Uri;Landroid/content/ContentValues;Ljava/lang/String;[Ljava/lang/String;)I", &[JValue::Object(&uri), JValue::Object(&publish), JValue::Object(&JObject::null()), JValue::Object(&JObject::null())])?.i()?;
        ensure!(updated == 1, "系统暂存的 APK 无法发布到下载目录");
        open_installer(env, activity, manager, &uri)
    })();
    if result.is_err() {
        clear_pending_exception(env);
        let _ = env.call_method(
            &resolver,
            "delete",
            "(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I",
            &[
                JValue::Object(&uri),
                JValue::Object(&JObject::null()),
                JValue::Object(&JObject::null()),
            ],
        );
    }
    result
}

fn install_from_download_manager(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    manager: &JObject<'_>,
    apk: &Path,
    title: &str,
    expected_sha256: &[u8; 32],
) -> Result<()> {
    let download = env.new_string("Download")?;
    let path = env
        .call_method(
            activity,
            "getExternalFilesDir",
            "(Ljava/lang/String;)Ljava/io/File;",
            &[JValue::Object(download.as_ref())],
        )?
        .l()?;
    ensure!(!path.is_null(), "应用外部下载目录不可用");
    let path = env
        .call_method(&path, "getAbsolutePath", "()Ljava/lang/String;", &[])?
        .l()?;
    let path = java_string(env, path)?;
    let staged = tempfile::Builder::new()
        .prefix("mygo-update-")
        .suffix(".apk")
        .tempfile_in(path)?;
    copy_apk(File::open(apk)?, staged.reopen()?)?;
    let service = env.new_string("download")?;
    let downloads = env
        .call_method(
            activity,
            "getSystemService",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            &[JValue::Object(service.as_ref())],
        )?
        .l()?;
    ensure!(!downloads.is_null(), "系统下载服务不可用");
    let display = env.new_string(title)?;
    let mime = env.new_string(APK_MIME)?;
    let path = env.new_string(staged.path().to_str().context("更新安装包路径编码无效")?)?;
    let size = i64::try_from(staged.as_file().metadata()?.len())?;
    let id = env
        .call_method(
            &downloads,
            "addCompletedDownload",
            "(Ljava/lang/String;Ljava/lang/String;ZLjava/lang/String;Ljava/lang/String;JZ)J",
            &[
                JValue::Object(display.as_ref()),
                JValue::Object(display.as_ref()),
                JValue::Bool(0),
                JValue::Object(mime.as_ref()),
                JValue::Object(path.as_ref()),
                JValue::Long(size),
                JValue::Bool(0),
            ],
        )?
        .j()?;
    ensure!(id > 0, "系统下载服务未接受已验证的 APK");
    let result = (|| -> Result<()> {
        let uri = env
            .call_method(
                &downloads,
                "getUriForDownloadedFile",
                "(J)Landroid/net/Uri;",
                &[JValue::Long(id)],
            )?
            .l()?;
        ensure!(!uri.is_null(), "系统下载服务未返回 APK 地址");
        let resolver = env
            .call_method(
                activity,
                "getContentResolver",
                "()Landroid/content/ContentResolver;",
                &[],
            )?
            .l()?;
        ensure!(
            digest(content_file(env, &resolver, &uri, "r")?)? == *expected_sha256,
            "系统暂存的 APK 完整性校验失败"
        );
        open_installer(env, activity, manager, &uri)
    })();
    if let Err(error) = result {
        clear_pending_exception(env);
        if let Ok(ids) = env.new_long_array(1)
            && env.set_long_array_region(&ids, 0, &[id]).is_ok()
        {
            let _ = env.call_method(
                &downloads,
                "remove",
                "([J)I",
                &[JValue::Object(ids.as_ref())],
            );
        }
        return Err(error);
    }
    // DownloadsProvider needs the file until the system installer finishes reading it.
    staged.keep()?;
    Ok(())
}

fn set_pending(env: &mut JNIEnv<'_>, fields: &JObject<'_>, pending: i32) -> Result<()> {
    let name = env.new_string("is_pending")?;
    let value = env
        .call_static_method(
            "java/lang/Integer",
            "valueOf",
            "(I)Ljava/lang/Integer;",
            &[JValue::Int(pending)],
        )?
        .l()?;
    env.call_method(
        fields,
        "put",
        "(Ljava/lang/String;Ljava/lang/Integer;)V",
        &[JValue::Object(name.as_ref()), JValue::Object(&value)],
    )?;
    Ok(())
}

fn content_file(
    env: &mut JNIEnv<'_>,
    resolver: &JObject<'_>,
    uri: &JObject<'_>,
    mode: &str,
) -> Result<File> {
    let mode = env.new_string(mode)?;
    let descriptor = env
        .call_method(
            resolver,
            "openFileDescriptor",
            "(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;",
            &[JValue::Object(uri), JValue::Object(mode.as_ref())],
        )?
        .l()?;
    ensure!(!descriptor.is_null(), "系统未返回 APK 文件描述符");
    let fd = env.call_method(&descriptor, "detachFd", "()I", &[])?.i()?;
    ensure!(fd >= 0, "系统返回了无效的 APK 文件描述符");
    // SAFETY: detachFd gives this caller sole ownership of the valid descriptor.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

fn copy_apk(mut input: File, mut output: File) -> Result<()> {
    std::io::copy(&mut input, &mut output)?;
    Ok(output.sync_all()?)
}

fn digest(mut input: File) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    std::io::copy(&mut input, &mut hash)?;
    Ok(hash.finalize().into())
}

fn open_installer(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    manager: &JObject<'_>,
    uri: &JObject<'_>,
) -> Result<()> {
    let install = intent(env, "android.intent.action.INSTALL_PACKAGE", uri)?;
    let component = env
        .call_method(
            manager,
            "resolveActivity",
            "(Landroid/content/Intent;I)Landroid/content/pm/ResolveInfo;",
            &[JValue::Object(&install), JValue::Int(MATCH_SYSTEM_DEFAULT)],
        )?
        .l()?;
    if component.is_null() {
        bail!("系统没有可用的 APK 安装器，请检查设备的安装限制");
    }
    let info = env
        .get_field(
            &component,
            "activityInfo",
            "Landroid/content/pm/ActivityInfo;",
        )?
        .l()?;
    ensure!(!info.is_null(), "系统 APK 安装器不可用");
    let package = env
        .get_field(&info, "packageName", "Ljava/lang/String;")?
        .l()?;
    let class = env.get_field(&info, "name", "Ljava/lang/String;")?.l()?;
    env.call_method(
        &install,
        "setClassName",
        "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
        &[JValue::Object(&package), JValue::Object(&class)],
    )?;
    env.call_method(
        &install,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(1)],
    )?;
    start_activity(env, activity, &install).context("无法打开安卓安装确认，请检查安装权限")
}

fn intent<'local>(
    env: &mut JNIEnv<'local>,
    action: &str,
    uri: &JObject<'_>,
) -> Result<JObject<'local>> {
    let action = env.new_string(action)?;
    Ok(env.new_object(
        "android/content/Intent",
        "(Ljava/lang/String;Landroid/net/Uri;)V",
        &[JValue::Object(action.as_ref()), JValue::Object(uri)],
    )?)
}

fn start_activity(
    env: &mut JNIEnv<'_>,
    activity: &JObject<'_>,
    intent: &JObject<'_>,
) -> Result<()> {
    env.call_method(
        activity,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[JValue::Object(intent)],
    )?;
    Ok(())
}

fn java_string(env: &mut JNIEnv<'_>, string: JObject<'_>) -> Result<String> {
    ensure!(!string.is_null(), "APK 缺少必要的包信息");
    Ok(env.get_string(&JString::from(string))?.into())
}

fn clear_pending_exception(env: &mut JNIEnv<'_>) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}
