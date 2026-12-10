use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    future::Future,
    io::Read,
    rc::Rc,
    sync::{
        Mutex,
        mpsc::{self, Sender},
    },
    task::{Context as TaskContext, Poll, Waker},
    thread,
    time::{Duration, Instant},
};

use aes::cipher::{BlockEncrypt, KeyInit};
use boa_engine::{
    Context, JsArgs, JsError, JsNativeError, JsResult, JsValue, Module, NativeFunction, Source,
    class::Class,
    job::{JobExecutor, SimpleJobExecutor},
    js_string,
    module::IdleModuleLoader,
    object::{
        ObjectInitializer,
        builtins::{AlignedVec, JsArrayBuffer, JsPromise, JsUint8Array},
    },
    property::{Attribute, PropertyKey},
    value::TryFromJs,
    vm::RuntimeLimits,
};
use boa_runtime::{
    console::NullLogger,
    extensions::{
        AbortControllerExtension, Base64Extension, ConsoleExtension, EncodingExtension,
        FetchExtension, RuntimeExtension, TimeoutExtension,
    },
    fetch::{ErrorFetcher, headers::JsHeaders, response::JsResponse},
};
use reqwest::{
    Url,
    blocking::{Client, Response},
    header::{HeaderMap, HeaderName, HeaderValue, LOCATION},
    redirect::Policy,
};
use serde_json::Value;

use super::{
    LoginInteraction, LoginPrompt, Provider, Settings, Storage, allows, display, read_optional,
    search_params,
};

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
// Some bundled online sources contain deeply nested generated JavaScript.
const ENGINE_STACK_BYTES: usize = 16 * 1024 * 1024;
const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;
static SCANNING: Mutex<()> = Mutex::new(());

#[derive(Clone)]
struct State {
    provider: Provider,
    settings: Settings,
    storage: Rc<RefCell<Storage>>,
    translations: BTreeMap<String, String>,
    permissions: Vec<String>,
    deadline: Instant,
    http: Option<Client>,
    interaction: Option<LoginInteraction>,
}

pub(super) fn exports(provider: &Provider) -> Result<BTreeSet<String>, String> {
    let _guard = SCANNING.lock().map_err(display)?;
    let provider = provider.clone();
    thread::Builder::new()
        .name("plugin-module-scan".into())
        .stack_size(ENGINE_STACK_BYTES)
        .spawn(move || discover_exports(&provider))
        .map_err(display)?
        .join()
        .map_err(|_| "Plugin discovery worker stopped".to_owned())?
}

fn discover_exports(provider: &Provider) -> Result<BTreeSet<String>, String> {
    let (mut context, module) = load(provider, false)?;
    let namespace = module.namespace(&mut context);
    let mut exports = BTreeSet::new();
    for key in namespace.own_property_keys(&mut context).map_err(display)? {
        if let PropertyKey::String(name) = key
            && namespace
                .get(name.clone(), &mut context)
                .map_err(display)?
                .as_callable()
                .is_some()
        {
            exports.insert(name.to_std_string_escaped());
        }
    }
    Ok(exports)
}

type Answer = Result<Value, String>;

#[derive(Debug)]
pub(super) struct Session(Sender<Invocation>);

struct Invocation {
    method: String,
    params: Value,
    reply: Sender<Answer>,
    interaction: Option<LoginInteraction>,
}

impl Session {
    pub(super) fn start(provider: Provider) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<Invocation>();
        thread::Builder::new()
            .name(format!("plugin-{}", provider.id))
            .stack_size(ENGINE_STACK_BYTES)
            .spawn(move || {
                let settings_path = provider.data_dir.join("settings.json");
                let runtime = load(&provider, true);
                drop(provider);
                let (mut context, module) = match runtime {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        if let Ok(call) = rx.recv() {
                            let _ = call.reply.send(Err(error));
                        }
                        return;
                    }
                };
                for call in rx {
                    let result = invoke(
                        &mut context,
                        &module,
                        &settings_path,
                        &call.method,
                        &call.params,
                        call.interaction,
                    );
                    if let Ok(state) = context_state(&context) {
                        let mut state = state.clone();
                        state.interaction = None;
                        context.insert_data(state);
                    }
                    let _ = call.reply.send(result);
                }
            })
            .map_err(display)?;
        Ok(Self(tx))
    }

    pub(super) fn call(
        &self,
        method: &str,
        params: Value,
        interaction: Option<LoginInteraction>,
    ) -> Result<Answer, String> {
        let (reply, answer) = mpsc::channel();
        let timeout = if interaction.is_some() {
            LOGIN_TIMEOUT
        } else {
            CALL_TIMEOUT
        };
        self.0
            .send(Invocation {
                method: method.into(),
                params,
                reply,
                interaction,
            })
            .map_err(|_| "Plugin stopped; retry".to_owned())?;
        answer
            .recv_timeout(timeout + Duration::from_secs(5))
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => "Plugin request timed out".into(),
                mpsc::RecvTimeoutError::Disconnected => "Plugin stopped; retry".into(),
            })
    }
}

fn invoke(
    context: &mut Context,
    module: &Module,
    settings_path: &std::path::Path,
    method: &str,
    params: &Value,
    interaction: Option<LoginInteraction>,
) -> Result<Value, String> {
    let mut state = context_state(context).map_err(display)?.clone();
    state.deadline = Instant::now()
        + if interaction.is_some() {
            LOGIN_TIMEOUT
        } else {
            CALL_TIMEOUT
        };
    state.settings = read_optional(settings_path)?;
    if interaction.is_some() && state.provider.id == "netease" {
        state.settings.insert("loginMethod".into(), "qr".into());
    }
    if state.provider.id == "kugou-lite" {
        state
            .settings
            .entry("autoVip".into())
            .or_insert_with(|| "0".into());
    }
    state.interaction = interaction;
    check_cancelled(&state).map_err(display)?;
    context.insert_data(state);
    let entry = module
        .get_value(js_string!(method), context)
        .map_err(display)?;
    let entry = entry
        .as_callable()
        .ok_or_else(|| format!("{method} is not callable"))?;
    let params = if params.is_null() {
        JsValue::undefined()
    } else {
        JsValue::from_json(params, context).map_err(display)?
    };
    let value = entry
        .call(&JsValue::undefined(), &[params], context)
        .map_err(|error| error_message(error, context))?;
    let value = match value.as_promise() {
        Some(promise) => wait(&promise, context).map_err(|error| error_message(error, context))?,
        None => value,
    };
    let value = value.to_json(context).map_err(display)?.unwrap_or_default();
    let state = context_state(context).map_err(display)?;
    if state.interaction.is_some() {
        check_cancelled(state).map_err(display)?;
        if value.is_null() {
            return Err("音源未确认登录状态".into());
        }
        state
            .provider
            .write_account_storage(&state.storage.borrow())?;
    }
    Ok(value)
}

fn load(provider: &Provider, running: bool) -> Result<(Context, Module), String> {
    let source = fs::File::open(&provider.entry).map_err(display)?;
    let mut bytes = Vec::new();
    source
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(display)?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("Plugin script exceeds 4 MiB".into());
    }
    let bytes = with_native_qr(provider, bytes)?;
    let mut storage_provider = provider.clone();
    storage_provider.session = Default::default();
    let state = State {
        provider: storage_provider,
        settings: read_optional(&provider.data_dir.join("settings.json"))?,
        storage: Rc::new(RefCell::new(provider.read_storage(running)?)),
        translations: provider.translations.clone(),
        permissions: provider.permissions.clone(),
        deadline: Instant::now() + CALL_TIMEOUT,
        http: running.then(http_client).transpose()?,
        interaction: None,
    };
    let mut context = Context::builder()
        .module_loader(Rc::new(IdleModuleLoader))
        .job_executor(Rc::new(SimpleJobExecutor::new()))
        .build()
        .map_err(display)?;
    let mut limits = RuntimeLimits::default();
    limits.set_loop_iteration_limit(5_000_000);
    context.set_runtime_limits(limits);
    context.insert_data(state);
    boa_runtime::register(
        (
            ConsoleExtension(NullLogger),
            FetchExtension(ErrorFetcher),
            TimeoutExtension,
            Base64Extension,
        ),
        None,
        &mut context,
    )
    .map_err(display)?;
    let global = context.global_object();
    if !global
        .has_property(js_string!("TextEncoder"), &mut context)
        .map_err(display)?
    {
        EncodingExtension
            .register(None, &mut context)
            .map_err(display)?;
    }
    if !global
        .has_property(js_string!("AbortController"), &mut context)
        .map_err(display)?
    {
        AbortControllerExtension
            .register(None, &mut context)
            .map_err(display)?;
    }
    context
        .eval(Source::from_bytes(
            r#"
        if (typeof AbortSignal.timeout !== "function") {
            AbortSignal.timeout = function(ms) {
                const controller = new AbortController();
                setTimeout(() => controller.abort(), ms);
                return controller.signal;
            };
        }
        if (typeof AbortSignal.any !== "function") {
            AbortSignal.any = function(signals) {
                const controller = new AbortController();
                for (const signal of signals) {
                    if (signal.aborted) { controller.abort(signal.reason); break; }
                    signal.addEventListener("abort", () => controller.abort(signal.reason));
                }
                return controller.signal;
            };
        }
    "#,
        ))
        .map_err(display)?;
    search_params::register(&mut context).map_err(display)?;
    context
        .register_global_builtin_callable(
            js_string!("fetch"),
            2,
            NativeFunction::from_async_fn(fetch),
        )
        .map_err(display)?;
    register_array_buffer(&mut context).map_err(display)?;
    register_host(provider, &mut context).map_err(display)?;
    let module = Module::parse(Source::from_bytes(&bytes), None, &mut context).map_err(display)?;
    wait(&module.load_link_evaluate(&mut context), &mut context)
        .map_err(|error| error_message(error, &mut context))?;
    Ok((context, module))
}

fn with_native_qr(provider: &Provider, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    use sha2::{Digest, Sha256};

    // The pinned QR login scripts decode PNG/JPEG inside JavaScript. Replace only
    // that local computation after checking the exact entry file.
    let (expected, original, adapted) = match (provider.id.as_str(), provider.version.as_str()) {
        ("qqmusic", "0.3.5") => (
            "eb844e219cd8409afefd19f26bcbd71ae8b371ff138271c3c3c68cfe1c84ae4d",
            "async function decodeQR(input) {",
            "async function decodeQR(input) { return host.decodeQrImage(input);",
        ),
        ("migu", "0.2.4") => (
            "a219c294e5f59427624a3ad6c74f2d5507f7fdcab494b0b6e66522e459c14189",
            "link = qrReader.readQR(dataBytes(picture));",
            "link = host.decodeQrImage(dataBytes(picture));",
        ),
        _ => return Ok(bytes),
    };
    if format!("{:x}", Sha256::digest(&bytes)) != expected {
        return Ok(bytes);
    }
    let mut text = String::from_utf8(bytes).map_err(display)?;
    if provider.id == "qqmusic" {
        // Replace the complete function body; the next top-level declaration is
        // part of the same hash-verified source.
        let start = text
            .find(original)
            .ok_or("找不到固定版本的二维码解码函数")?;
        let end = text[start..]
            .find("\n// wechat-host.js")
            .ok_or("找不到二维码解码函数边界")?;
        text.replace_range(start..start + end, &format!("{adapted} }}\n"));
    } else {
        text = text.replacen(original, adapted, 1);
    }
    Ok(text.into_bytes())
}

fn wait(promise: &JsPromise, context: &mut Context) -> JsResult<JsValue> {
    use boa_engine::builtins::promise::PromiseState;
    let state = context_state(context)?;
    let deadline = state.deadline;
    let interaction = state.interaction.clone();
    let executor = context
        .downcast_job_executor::<SimpleJobExecutor>()
        .ok_or_else(|| error("Plugin job executor is unavailable"))?;
    let context = RefCell::new(context);
    let mut jobs = std::pin::pin!(executor.run_jobs_async(&context));
    let mut task = TaskContext::from_waker(Waker::noop());
    let mut drained = false;
    while Instant::now() < deadline {
        if interaction
            .as_ref()
            .is_some_and(LoginInteraction::cancelled)
        {
            return Err(error("已取消音源登录"));
        }
        match promise.state() {
            PromiseState::Fulfilled(value) => return Ok(value),
            PromiseState::Rejected(error) => return Err(JsError::from_opaque(error)),
            PromiseState::Pending if drained => {
                return Err(error("Plugin request did not resolve"));
            }
            PromiseState::Pending => {
                if let Poll::Ready(result) = jobs.as_mut().poll(&mut task) {
                    result?;
                    drained = true;
                } else {
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }
    Err(error("Plugin request timed out"))
}

fn error_message(error: JsError, context: &mut Context) -> String {
    let message = error.to_string();
    let Ok(value) = error.into_opaque(context) else {
        return message;
    };
    let Some(object) = value.as_object() else {
        return message;
    };
    let code = object
        .get(js_string!("code"), context)
        .ok()
        .and_then(|value| value.as_string().map(|s| s.to_std_string_escaped()));
    match code {
        Some(code) if !code.is_empty() => format!("{code}: {message}"),
        _ => message,
    }
}

fn register_host(provider: &Provider, context: &mut Context) -> JsResult<()> {
    let storage = ObjectInitializer::new(context)
        .function(
            NativeFunction::from_fn_ptr(storage_get),
            js_string!("get"),
            1,
        )
        .function(
            NativeFunction::from_fn_ptr(storage_set),
            js_string!("set"),
            2,
        )
        .function(
            NativeFunction::from_fn_ptr(storage_remove),
            js_string!("remove"),
            1,
        )
        .build();
    let crypto = ObjectInitializer::new(context)
        .function(NativeFunction::from_fn_ptr(md5), js_string!("md5"), 1)
        .function(
            NativeFunction::from_fn_ptr(aes_ecb),
            js_string!("aesEcbEncrypt"),
            2,
        )
        .build();
    let secure = NativeFunction::from_fn_ptr(|_, _, _| {
        Err(error(
            "unsupported: interactive plugin authentication is unavailable",
        ))
    });
    let dir = plugin_path(&provider.dir);
    let data_dir = plugin_path(&provider.data_dir);
    let mut host = ObjectInitializer::new(context);
    host.property(js_string!("storage"), storage, Attribute::all())
        .property(js_string!("crypto"), crypto, Attribute::all())
        .property(
            js_string!("platform"),
            js_string!(go_platform()),
            Attribute::all(),
        )
        .property(js_string!("arch"), js_string!(go_arch()), Attribute::all())
        .property(
            js_string!("dir"),
            js_string!(dir.as_str()),
            Attribute::all(),
        )
        .property(
            js_string!("dataDir"),
            js_string!(data_dir.as_str()),
            Attribute::all(),
        )
        .function(
            NativeFunction::from_fn_ptr(setting),
            js_string!("setting"),
            1,
        )
        .function(NativeFunction::from_fn_ptr(translate), js_string!("t"), 1)
        .function(
            NativeFunction::from_fn_ptr(|_, _, _| Ok(js_string!("zh-CN").into())),
            js_string!("language"),
            0,
        )
        .function(
            NativeFunction::from_fn_ptr(sign_in_prompt),
            js_string!("signInPrompt"),
            1,
        )
        .function(
            NativeFunction::from_fn_ptr(decode_qr_image),
            js_string!("decodeQrImage"),
            1,
        )
        .function(secure.clone(), js_string!("waitForRedirect"), 1)
        .function(secure, js_string!("openURL"), 1)
        .function(
            NativeFunction::from_fn_ptr(|_, _, _| {
                Err(error("unsupported: external process execution is disabled"))
            }),
            js_string!("spawn"),
            2,
        );
    // Bilibili's pinned plugin uses its native QR flow when there is no embedded browser.
    if provider.id != "bilibili" {
        host.function(
            NativeFunction::from_fn_ptr(|_, _, _| Err(error("此音源仅支持扫码登录"))),
            js_string!("webSignIn"),
            1,
        );
    }
    let host = host.build();
    context.register_global_property(js_string!("host"), host, Attribute::all())
}

fn sign_in_prompt(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let state = context_state(context)?.clone();
    if let Some(interaction) = state.interaction.as_ref() {
        check_cancelled(&state)?;
        let value = args
            .get_or_undefined(0)
            .to_json(context)?
            .unwrap_or_default();
        let prompt: LoginPrompt =
            serde_json::from_value(value).map_err(|_| error("无效的音源登录提示"))?;
        if prompt.qr.len() > 2048 || prompt.text.len() > 2048 {
            return Err(error("音源登录提示过长"));
        }
        (interaction.show)(prompt);
        return Ok(JsValue::undefined());
    }
    let text = js_string!("text");
    if let Some(prompt) = args.get_or_undefined(0).as_object()
        && prompt.own_property_keys(context)? == [PropertyKey::from(text.clone())]
        && prompt.get(text, context)?.is_string()
    {
        // Settings-based NAS plugins use a text-only prompt to report connection progress.
        return Ok(JsValue::undefined());
    }
    Err(error(
        "unsupported: interactive plugin authentication is unavailable",
    ))
}

fn check_cancelled(state: &State) -> JsResult<()> {
    if state
        .interaction
        .as_ref()
        .is_some_and(LoginInteraction::cancelled)
    {
        return Err(error("已取消音源登录"));
    }
    Ok(())
}

fn decode_qr_image(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let state = context_state(context)?;
    check_cancelled(state)?;
    if !matches!(state.provider.id.as_str(), "qqmusic" | "migu") || state.interaction.is_none() {
        return Err(error("二维码识别只用于当前音源登录"));
    }
    let image = args
        .get_or_undefined(0)
        .as_object()
        .and_then(|value| JsUint8Array::from_object(value.clone()).ok())
        .ok_or_else(|| error("无法读取登录二维码图像"))?;
    if image.length(context)? > 1024 * 1024 {
        return Err(error("登录二维码图像过大"));
    }
    let bytes = image.to_vec(context)?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| error("登录二维码图像格式无效"))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let gray = reader
        .decode()
        .map_err(|_| error("无法读取登录二维码图像"))?
        .into_luma8();
    let mut decoder = quircs::Quirc::default();
    for code in decoder
        .identify(gray.width() as usize, gray.height() as usize, gray.as_raw())
        .flatten()
    {
        if let Ok(decoded) = code.decode()
            && decoded.payload.len() <= 2048
            && let Ok(payload) = String::from_utf8(decoded.payload)
            && !payload.is_empty()
        {
            return Ok(js_string!(payload).into());
        }
    }
    Err(error("无法识别平台发送的登录二维码"))
}

fn plugin_path(path: &std::path::Path) -> String {
    let path = path.to_string_lossy();
    path.strip_prefix(r"\\?\")
        .unwrap_or(&path)
        .replace('\\', "/")
}

fn go_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else {
        std::env::consts::OS
    }
}

fn go_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        arch => arch,
    }
}

fn context_state(context: &Context) -> JsResult<&State> {
    context
        .get_data::<State>()
        .ok_or_else(|| error("Plugin host state is unavailable"))
}

fn string_arg(args: &[JsValue], index: usize, context: &mut Context) -> JsResult<String> {
    Ok(args
        .get_or_undefined(index)
        .to_string(context)?
        .to_std_string_escaped())
}

fn setting(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let key = string_arg(args, 0, context)?;
    Ok(js_string!(
        context_state(context)?
            .settings
            .get(&key)
            .map(String::as_str)
            .unwrap_or_default()
    )
    .into())
}

fn translate(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let text = string_arg(args, 0, context)?;
    Ok(js_string!(
        context_state(context)?
            .translations
            .get(&text)
            .unwrap_or(&text)
            .as_str()
    )
    .into())
}

fn storage_get(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let key = string_arg(args, 0, context)?;
    let value = context_state(context)?.storage.borrow().get(&key).cloned();
    match value {
        Some(value) => JsValue::from_json(&value, context),
        None => Ok(JsValue::undefined()),
    }
}

fn storage_set(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let key = string_arg(args, 0, context)?;
    let value = args
        .get_or_undefined(1)
        .to_json(context)?
        .unwrap_or_default();
    let state = context_state(context)?;
    check_cancelled(state)?;
    let mut storage = state.storage.borrow_mut();
    let previous = storage.insert(key.clone(), value);
    if state.http.is_some()
        && !(state.interaction.is_some() && state.provider.protected_key(&key))
        && let Err(err) = state.provider.write_storage(&storage, &key)
    {
        if let Some(previous) = previous {
            storage.insert(key, previous);
        } else {
            storage.remove(&key);
        }
        return Err(error(err));
    }
    Ok(JsValue::undefined())
}

fn storage_remove(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let key = string_arg(args, 0, context)?;
    let state = context_state(context)?;
    check_cancelled(state)?;
    let mut storage = state.storage.borrow_mut();
    if let Some(previous) = storage.remove(&key)
        && state.http.is_some()
        && !(state.interaction.is_some() && state.provider.protected_key(&key))
        && let Err(err) = state.provider.write_storage(&storage, &key)
    {
        storage.insert(key, previous);
        return Err(error(err));
    }
    Ok(JsValue::undefined())
}

fn md5(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let text = string_arg(args, 0, context)?;
    Ok(js_string!(format!("{:x}", md5::compute(text.as_bytes())).as_str()).into())
}

fn aes_ecb(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let key = string_arg(args, 0, context)?;
    let text = string_arg(args, 1, context)?;
    let mut data = text.into_bytes();
    let padding = 16 - data.len() % 16;
    data.resize(data.len() + padding, padding as u8);
    fn encrypt<C: BlockEncrypt + KeyInit>(key: &[u8], data: &mut [u8]) -> JsResult<()> {
        let cipher = C::new_from_slice(key).map_err(|_| error("Invalid AES key"))?;
        let (blocks, _) = data.as_chunks_mut::<16>();
        for bytes in blocks {
            cipher.encrypt_block(aes::cipher::Block::<C>::from_mut_slice(bytes));
        }
        Ok(())
    }
    match key.len() {
        16 => encrypt::<aes::Aes128>(key.as_bytes(), &mut data)?,
        24 => encrypt::<aes::Aes192>(key.as_bytes(), &mut data)?,
        32 => encrypt::<aes::Aes256>(key.as_bytes(), &mut data)?,
        _ => return Err(error("Invalid AES key")),
    }
    let hex = data
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(js_string!(hex.as_str()).into())
}

fn register_array_buffer(context: &mut Context) -> JsResult<()> {
    let response = context
        .global_object()
        .get(js_string!("Response"), context)?;
    let Some(response) = response.as_object() else {
        return Err(error("Response is unavailable"));
    };
    let prototype = response.get(js_string!("prototype"), context)?;
    let Some(prototype) = prototype.as_object() else {
        return Err(error("Response prototype is unavailable"));
    };
    let callback = NativeFunction::from_async_fn(async |this, _, context| {
        let object = this
            .as_object()
            .and_then(|object| object.downcast::<JsResponse>().ok())
            .ok_or_else(|| error("Expected a Response"))?;
        let bytes = object.borrow().data().body();
        let bytes = AlignedVec::from_iter(0, bytes.iter().copied());
        Ok(JsArrayBuffer::from_byte_block(bytes, &mut context.borrow_mut())?.into())
    })
    .to_js_function(context.realm());
    prototype.set(js_string!("arrayBuffer"), callback, true, context)?;
    Ok(())
}

async fn fetch(
    _: &JsValue,
    args: &[JsValue],
    context: &RefCell<&mut Context>,
) -> JsResult<JsValue> {
    let (state, request) = {
        let mut context = context.borrow_mut();
        (
            context_state(&context)?.clone(),
            parse_request(args, &mut context)?,
        )
    };
    let response = fetch_request(&state, request).map_err(error)?;
    let url = js_string!(response.url().as_str());
    let status = response.status();
    let headers = response.headers().clone();
    let mut buf = Vec::new();
    response
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| error("Cannot read plugin response"))?;
    if buf.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(error("Plugin HTTP response exceeds 16 MiB"));
    }
    let mut response = http::Response::new(buf);
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    Ok(Class::from_data(JsResponse::basic(url, response), &mut context.borrow_mut())?.into())
}

struct Request {
    url: Url,
    method: reqwest::Method,
    headers: HeaderMap,
    body: Vec<u8>,
    redirect: String,
}

fn parse_request(args: &[JsValue], context: &mut Context) -> JsResult<Request> {
    use boa_runtime::fetch::request::JsRequest;
    let original = args
        .get_or_undefined(0)
        .as_object()
        .and_then(|object| object.downcast::<JsRequest>().ok());
    let mut request = if let Some(original) = original {
        let req = original.borrow();
        let req = req.data().inner();
        Request {
            url: http_url(&req.uri().to_string()).map_err(error)?,
            method: req.method().clone(),
            headers: req.headers().clone(),
            body: req.body().clone(),
            redirect: "follow".into(),
        }
    } else {
        Request {
            url: http_url(&string_arg(args, 0, context)?).map_err(error)?,
            method: reqwest::Method::GET,
            headers: HeaderMap::new(),
            body: Vec::new(),
            redirect: "follow".into(),
        }
    };
    if let Some(options) = args.get_or_undefined(1).as_object() {
        let method = options.get(js_string!("method"), context)?;
        if !method.is_undefined() {
            let method = method
                .to_string(context)?
                .to_std_string_escaped()
                .to_ascii_uppercase();
            request.method = reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|_| error("Unsupported HTTP method"))?;
        }
        let headers = options.get(js_string!("headers"), context)?;
        if !headers.is_null_or_undefined() {
            request.headers = JsHeaders::try_from_js(&headers, context)?
                .as_header_map()
                .borrow()
                .clone();
        }
        let body = options.get(js_string!("body"), context)?;
        if !body.is_null_or_undefined() {
            request.body = request_bytes(body, context)?;
        }
        let redirect = options.get(js_string!("redirect"), context)?;
        if !redirect.is_undefined() {
            request.redirect = redirect.to_string(context)?.to_std_string_escaped();
        }
        if let Some(signal) = options.get(js_string!("signal"), context)?.as_object()
            && signal.get(js_string!("aborted"), context)?.to_boolean()
        {
            return Err(error("HTTP request was aborted"));
        }
    }
    request.headers.remove("host");
    request.headers.remove("content-length");
    if matches!(request.method.as_str(), "CONNECT" | "TRACE" | "TRACK") {
        return Err(error("Unsupported HTTP method"));
    }
    Ok(request)
}

fn request_bytes(body: JsValue, context: &mut Context) -> JsResult<Vec<u8>> {
    if let Some(object) = body.as_object() {
        if let Ok(bytes) = JsUint8Array::from_object(object.clone()) {
            return bytes.to_vec(context);
        }
        if let Ok(buffer) = JsArrayBuffer::from_object(object) {
            return buffer.to_vec().ok_or_else(|| error("Detached ArrayBuffer"));
        }
    }
    Ok(body
        .to_string(context)?
        .to_std_string_escaped()
        .into_bytes())
}

fn fetch_request(state: &State, mut request: Request) -> Result<Response, String> {
    check_cancelled(state).map_err(display)?;
    let client = state
        .http
        .as_ref()
        .ok_or("Network calls are disabled while discovering a plugin")?;
    for redirect_count in 0..=MAX_REDIRECTS {
        if !allows(
            &state.permissions,
            request.url.host_str().unwrap_or_default(),
        ) {
            return Err(format!(
                "network permission denied for {}",
                request.url.host_str().unwrap_or_default()
            ));
        }
        let remaining = state.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Plugin HTTP request timed out".into());
        }
        let response = client
            .request(request.method.clone(), request.url.clone())
            .headers(request.headers.clone())
            .body(request.body.clone())
            .timeout(remaining.min(Duration::from_secs(12)))
            .send()
            .map_err(network_error)?;
        if let Some(next) = redirect_to(&response)? {
            if request.redirect == "manual" {
                return Ok(response);
            }
            if request.redirect == "error" {
                return Err("Plugin HTTP redirect denied".into());
            }
            if redirect_count == MAX_REDIRECTS {
                break;
            }
            if next.origin() != request.url.origin() {
                request.headers.clear();
            }
            if response.status().as_u16() == 303
                || matches!(response.status().as_u16(), 301 | 302)
                    && request.method == reqwest::Method::POST
            {
                if request.method != reqwest::Method::HEAD {
                    request.method = reqwest::Method::GET;
                }
                request.body.clear();
                request.headers.remove("content-type");
            }
            request.url = next;
        } else {
            return Ok(response);
        }
    }
    Err("Too many plugin HTTP redirects".into())
}

pub(super) fn open_media(
    mut url: Url,
    headers: &BTreeMap<String, String>,
    deadline: Option<Duration>,
) -> Result<Response, String> {
    let client = client_builder()
        .timeout(deadline.unwrap_or(Duration::from_secs(12)))
        .build()
        .map_err(network_error)?;
    let mut headers = headers
        .iter()
        .map(|(key, value)| {
            Ok((
                HeaderName::from_bytes(key.as_bytes()).map_err(display)?,
                HeaderValue::from_str(value).map_err(display)?,
            ))
        })
        .collect::<Result<HeaderMap, String>>()?;
    headers.remove("host");
    headers.remove("content-length");
    for _ in 0..=MAX_REDIRECTS {
        let mut request = client.get(url.clone()).headers(headers.clone());
        if let Some(deadline) = deadline {
            request = request.timeout(deadline);
        }
        let response = request.send().map_err(network_error)?;
        match redirect_to(&response)? {
            Some(next) => {
                if next.origin() != url.origin() {
                    headers.clear();
                }
                url = next;
            }
            None => return response.error_for_status().map_err(network_error),
        }
    }
    Err("Too many media redirects".into())
}

fn redirect_to(response: &Response) -> Result<Option<Url>, String> {
    if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }
    let Some(location) = response.headers().get(LOCATION) else {
        return Ok(None);
    };
    let next = response
        .url()
        .join(location.to_str().map_err(display)?)
        .map_err(display)?;
    http_url(next.as_str()).map(Some)
}

pub(super) fn http_url(url: &str) -> Result<Url, String> {
    let url = Url::parse(url).map_err(|_| "Invalid HTTP URL".to_owned())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Expected an HTTP(S) URL without embedded credentials".into());
    }
    Ok(url)
}

fn http_client() -> Result<Client, String> {
    client_builder().build().map_err(network_error)
}

fn client_builder() -> reqwest::blocking::ClientBuilder {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .redirect(Policy::none())
}

fn network_error(error: reqwest::Error) -> String {
    error.without_url().to_string()
}

pub(super) fn error(message: impl Into<String>) -> JsError {
    JsNativeError::error().with_message(message.into()).into()
}
