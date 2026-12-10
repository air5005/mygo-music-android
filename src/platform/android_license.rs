use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, ensure};
use jni::errors::Error as JniError;
use jni::objects::{JByteArray, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use winit::platform::android::activity::AndroidApp;

const STORE: &str = "AndroidKeyStore";
const ALIAS: &str = "mygo-music-rust-license-session";
const INSTALLATION_ALIAS: &str = "mygo-music-rust-installation-approval";
const SOURCE_ALIAS: &str = "mygo-music-rust-source-session";
const TRANSFORMATION: &str = "AES/GCM/NoPadding";
const VERSION: u8 = 1;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const HEADER_LEN: usize = 1 + NONCE_LEN;
const MAX_PLAINTEXT: usize = 64 * 1024;
const ENCRYPT_MODE: i32 = 1;
const DECRYPT_MODE: i32 = 2;
const PURPOSE_ENCRYPT_DECRYPT: i32 = 3;

static KEY_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn protect(app: &AndroidApp, data: &[u8]) -> Result<Vec<u8>> {
    protect_with_alias(app, ALIAS, data)
}

pub(super) fn protect_installation(app: &AndroidApp, data: &[u8]) -> Result<Vec<u8>> {
    protect_with_alias(app, INSTALLATION_ALIAS, data)
}

pub(super) fn protect_source(app: &AndroidApp, data: &[u8]) -> Result<Vec<u8>> {
    protect_with_alias(app, SOURCE_ALIAS, data)
}

pub(super) fn unprotect_source(app: &AndroidApp, data: &[u8]) -> Result<Vec<u8>> {
    unprotect_with_alias(app, SOURCE_ALIAS, data)
}

fn protect_with_alias(app: &AndroidApp, alias: &str, data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() <= MAX_PLAINTEXT, "授权会话数据过长");
    let _lock = KEY_LOCK
        .lock()
        .map_err(|_| anyhow!("Android 授权存储暂不可用"))?;
    with_jni(app, |env| {
        let store = open_store(env)?;
        let alias = env.new_string(alias)?;
        let cipher = open_encryption_cipher(env, &store, &alias)?;
        let iv = env.call_method(&cipher, "getIV", "()[B", &[])?.l()?;
        ensure!(!iv.is_null(), "Android Keystore 未生成会话随机数");
        let nonce = env.convert_byte_array(JByteArray::from(iv))?;
        ensure!(
            nonce.len() == NONCE_LEN,
            "Android Keystore 生成了无效的会话随机数"
        );
        authenticate_header(env, &cipher)?;
        let plaintext = env.byte_array_from_slice(data)?;
        let ciphertext = do_final(env, &cipher, &plaintext);
        wipe_java_array(env, &plaintext)?;
        let ciphertext = env.convert_byte_array(ciphertext?)?;
        ensure!(
            ciphertext.len() == data.len() + TAG_LEN,
            "Android Keystore 加密长度无效"
        );
        let mut record = Vec::with_capacity(HEADER_LEN + ciphertext.len());
        record.push(VERSION);
        record.extend_from_slice(&nonce);
        record.extend_from_slice(&ciphertext);
        Ok(record)
    })
    .context("无法保护 Android 授权会话")
}

pub(super) fn unprotect(app: &AndroidApp, record: &[u8]) -> Result<Vec<u8>> {
    unprotect_with_alias(app, ALIAS, record)
}

pub(super) fn unprotect_installation(app: &AndroidApp, record: &[u8]) -> Result<Vec<u8>> {
    unprotect_with_alias(app, INSTALLATION_ALIAS, record)
}

fn unprotect_with_alias(app: &AndroidApp, alias: &str, record: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        (HEADER_LEN + TAG_LEN..=HEADER_LEN + TAG_LEN + MAX_PLAINTEXT).contains(&record.len())
            && record.first() == Some(&VERSION),
        "Android 授权会话记录无效，请重新登录"
    );
    let _lock = KEY_LOCK
        .lock()
        .map_err(|_| anyhow!("Android 授权存储暂不可用"))?;
    with_jni(app, |env| {
        let store = open_store(env)?;
        let alias = env.new_string(alias)?;
        let key = get_key(env, &store, &alias)?;
        ensure!(!key.is_null(), "本机 Android 授权密钥不存在");
        let cipher = cipher(env)?;
        let iv = env.byte_array_from_slice(&record[1..HEADER_LEN])?;
        let spec = env.new_object(
            "javax/crypto/spec/GCMParameterSpec",
            "(I[B)V",
            &[
                JValue::Int((TAG_LEN * 8) as i32),
                JValue::Object(iv.as_ref()),
            ],
        )?;
        env.call_method(
            &cipher,
            "init",
            "(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V",
            &[
                JValue::Int(DECRYPT_MODE),
                JValue::Object(&key),
                JValue::Object(&spec),
            ],
        )?;
        authenticate_header(env, &cipher)?;
        let ciphertext = env.byte_array_from_slice(&record[HEADER_LEN..])?;
        let plaintext = do_final(env, &cipher, &ciphertext)?;
        let bytes = env.convert_byte_array(&plaintext);
        wipe_java_array(env, &plaintext)?;
        Ok(bytes?)
    })
    .context("无法解密 Android 授权会话，请重新登录")
}

pub(super) fn forget(app: &AndroidApp) -> Result<()> {
    let _lock = KEY_LOCK
        .lock()
        .map_err(|_| anyhow!("Android 授权存储暂不可用"))?;
    with_jni(app, |env| {
        let store = open_store(env)?;
        let alias = env.new_string(ALIAS)?;
        if env
            .call_method(
                &store,
                "containsAlias",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(alias.as_ref())],
            )?
            .z()?
        {
            delete_key(env, &store, &alias)?;
        }
        Ok(())
    })
    .context("无法删除 Android 授权会话密钥")
}

pub(super) fn is_television(app: &AndroidApp) -> Result<bool> {
    with_jni(app, |env| {
        // SAFETY: The live AndroidApp owns the activity global reference for the duration of this call.
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        let manager = env
            .call_method(
                &activity,
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            )?
            .l()?;
        let feature = env.new_string("android.software.leanback")?;
        Ok(env
            .call_method(
                &manager,
                "hasSystemFeature",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(feature.as_ref())],
            )?
            .z()?)
    })
}

pub(super) fn installed_build(app: &AndroidApp) -> Result<i64> {
    with_jni(app, |env| {
        // SAFETY: AndroidApp retains the global Activity reference throughout this call.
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
        let name = env
            .call_method(&activity, "getPackageName", "()Ljava/lang/String;", &[])?
            .l()?;
        let info = env
            .call_method(
                &manager,
                "getPackageInfo",
                "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
                &[JValue::Object(&name), JValue::Int(0)],
            )?
            .l()?;
        let version = if sdk >= 28 {
            env.call_method(&info, "getLongVersionCode", "()J", &[])?
                .j()?
        } else {
            i64::from(env.get_field(&info, "versionCode", "I")?.i()?)
        };
        ensure!(version > 0, "Android 返回了无效的应用版本号");
        Ok(version)
    })
    .context("无法读取已安装的 Android 版本号")
}

fn with_jni<T>(app: &AndroidApp, work: impl FnOnce(&mut JNIEnv<'_>) -> Result<T>) -> Result<T> {
    // SAFETY: AndroidApp retains ownership of its Java VM throughout this call.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast())? };
    let mut env = vm.attach_current_thread()?;
    let result = env.with_local_frame(32, work);
    if env.exception_check()? {
        env.exception_clear()?;
    }
    result
}

fn open_store<'local>(env: &mut JNIEnv<'local>) -> Result<JObject<'local>> {
    let provider = env.new_string(STORE)?;
    let store = env
        .call_static_method(
            "java/security/KeyStore",
            "getInstance",
            "(Ljava/lang/String;)Ljava/security/KeyStore;",
            &[JValue::Object(provider.as_ref())],
        )?
        .l()?;
    env.call_method(
        &store,
        "load",
        "(Ljava/security/KeyStore$LoadStoreParameter;)V",
        &[JValue::Object(&JObject::null())],
    )?;
    Ok(store)
}

fn get_key<'local>(
    env: &mut JNIEnv<'local>,
    store: &JObject<'_>,
    alias: &JString<'_>,
) -> Result<JObject<'local>> {
    Ok(env
        .call_method(
            store,
            "getKey",
            "(Ljava/lang/String;[C)Ljava/security/Key;",
            &[
                JValue::Object(alias.as_ref()),
                JValue::Object(&JObject::null()),
            ],
        )?
        .l()?)
}

fn generate_key<'local>(env: &mut JNIEnv<'local>, alias: &JString<'_>) -> Result<JObject<'local>> {
    let algorithm = env.new_string("AES")?;
    let provider = env.new_string(STORE)?;
    let generator = env
        .call_static_method(
            "javax/crypto/KeyGenerator",
            "getInstance",
            "(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/KeyGenerator;",
            &[
                JValue::Object(algorithm.as_ref()),
                JValue::Object(provider.as_ref()),
            ],
        )?
        .l()?;
    let builder = env.new_object(
        "android/security/keystore/KeyGenParameterSpec$Builder",
        "(Ljava/lang/String;I)V",
        &[
            JValue::Object(alias.as_ref()),
            JValue::Int(PURPOSE_ENCRYPT_DECRYPT),
        ],
    )?;
    env.call_method(
        &builder,
        "setKeySize",
        "(I)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
        &[JValue::Int(256)],
    )?;
    for (method, value) in [
        ("setBlockModes", "GCM"),
        ("setEncryptionPaddings", "NoPadding"),
    ] {
        let value = env.new_string(value)?;
        let values = env.new_object_array(1, "java/lang/String", value)?;
        env.call_method(
            &builder,
            method,
            "([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
            &[JValue::Object(values.as_ref())],
        )?;
    }
    let spec = env
        .call_method(
            &builder,
            "build",
            "()Landroid/security/keystore/KeyGenParameterSpec;",
            &[],
        )?
        .l()?;
    env.call_method(
        &generator,
        "init",
        "(Ljava/security/spec/AlgorithmParameterSpec;)V",
        &[JValue::Object(&spec)],
    )?;
    Ok(env
        .call_method(&generator, "generateKey", "()Ljavax/crypto/SecretKey;", &[])?
        .l()?)
}

fn cipher<'local>(env: &mut JNIEnv<'local>) -> Result<JObject<'local>> {
    let name = env.new_string(TRANSFORMATION)?;
    Ok(env
        .call_static_method(
            "javax/crypto/Cipher",
            "getInstance",
            "(Ljava/lang/String;)Ljavax/crypto/Cipher;",
            &[JValue::Object(name.as_ref())],
        )?
        .l()?)
}

fn open_encryption_cipher<'local>(
    env: &mut JNIEnv<'local>,
    store: &JObject<'_>,
    alias: &JString<'_>,
) -> Result<JObject<'local>> {
    let key = get_key(env, store, alias)?;
    let key = if key.is_null() {
        generate_key(env, alias)?
    } else {
        key
    };
    let mut active = cipher(env)?;
    match init_encryption(env, &active, &key) {
        Ok(()) => {}
        Err(JniError::JavaException) => {
            let exception = env.exception_occurred()?;
            env.exception_clear()?;
            if !env.is_instance_of(
                exception,
                "android/security/keystore/KeyPermanentlyInvalidatedException",
            )? {
                return Err(JniError::JavaException.into());
            }
            delete_key(env, store, alias)?;
            let replacement = generate_key(env, alias)?;
            active = cipher(env)?;
            init_encryption(env, &active, &replacement)?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(active)
}

fn delete_key(env: &mut JNIEnv<'_>, store: &JObject<'_>, alias: &JString<'_>) -> Result<()> {
    env.call_method(
        store,
        "deleteEntry",
        "(Ljava/lang/String;)V",
        &[JValue::Object(alias.as_ref())],
    )?;
    Ok(())
}

fn init_encryption(
    env: &mut JNIEnv<'_>,
    cipher: &JObject<'_>,
    key: &JObject<'_>,
) -> jni::errors::Result<()> {
    env.call_method(
        cipher,
        "init",
        "(ILjava/security/Key;)V",
        &[JValue::Int(ENCRYPT_MODE), JValue::Object(key)],
    )?;
    Ok(())
}

fn authenticate_header(env: &mut JNIEnv<'_>, cipher: &JObject<'_>) -> Result<()> {
    let version = env.byte_array_from_slice(&[VERSION])?;
    env.call_method(
        cipher,
        "updateAAD",
        "([B)V",
        &[JValue::Object(version.as_ref())],
    )?;
    Ok(())
}

fn do_final<'local>(
    env: &mut JNIEnv<'local>,
    cipher: &JObject<'_>,
    data: &JByteArray<'_>,
) -> Result<JByteArray<'local>> {
    let result = env
        .call_method(
            cipher,
            "doFinal",
            "([B)[B",
            &[JValue::Object(data.as_ref())],
        )?
        .l()?;
    ensure!(!result.is_null(), "Android Keystore 未返回会话数据");
    Ok(JByteArray::from(result))
}

fn wipe_java_array(env: &mut JNIEnv<'_>, data: &JByteArray<'_>) -> Result<()> {
    if env.exception_check()? {
        env.exception_clear()?;
    }
    env.call_static_method(
        "java/util/Arrays",
        "fill",
        "([BB)V",
        &[JValue::Object(data.as_ref()), JValue::Byte(0)],
    )?;
    Ok(())
}
