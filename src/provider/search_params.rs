use boa_engine::{
    Context, JsData, JsResult, JsString, JsValue, boa_class, js_string, object::builtins::JsArray,
    property::PropertyKey, value::Convert,
};
use boa_gc::{Finalize, Trace};
use reqwest::Url;

#[derive(Debug, JsData, Trace, Finalize)]
struct SearchParams(Vec<(String, String)>);

pub(super) fn register(context: &mut Context) -> JsResult<()> {
    context.register_global_class::<SearchParams>()
}

#[boa_class(rename = "URLSearchParams")]
#[boa(rename_all = "camelCase")]
impl SearchParams {
    #[boa(constructor)]
    fn new(init: Option<JsValue>, context: &mut Context) -> JsResult<Self> {
        let Some(init) = init.filter(|value| !value.is_null_or_undefined()) else {
            return Ok(Self(Vec::new()));
        };
        if let Some(object) = init.as_object() {
            if let Some(params) = object.downcast_ref::<Self>() {
                return Ok(Self(params.0.clone()));
            }
            if object.is_array() {
                let items = JsArray::from_object(object)?;
                let mut pairs = Vec::new();
                for i in 0..items.length(context)? {
                    let value = items.get(i, context)?;
                    let pair = value.as_object().ok_or_else(|| {
                        super::host::error("Expected a URL query name/value pair")
                    })?;
                    let pair = JsArray::from_object(pair)?;
                    if pair.length(context)? != 2 {
                        return Err(super::host::error("Expected a URL query name/value pair"));
                    }
                    let key = pair
                        .get(0, context)?
                        .to_string(context)?
                        .to_std_string_escaped();
                    let value = pair
                        .get(1, context)?
                        .to_string(context)?
                        .to_std_string_escaped();
                    pairs.push((key, value));
                }
                return Ok(Self(pairs));
            }
            let mut pairs = Vec::new();
            for key in object.own_property_keys(context)? {
                let name = match &key {
                    PropertyKey::String(key) => key.to_std_string_escaped(),
                    PropertyKey::Index(index) => index.get().to_string(),
                    PropertyKey::Symbol(_) => continue,
                };
                let value = object
                    .get(key, context)?
                    .to_string(context)?
                    .to_std_string_escaped();
                pairs.push((name, value));
            }
            Ok(Self(pairs))
        } else {
            let query = init.to_string(context)?.to_std_string_escaped();
            let mut url = url_for_serialization();
            url.set_query(Some(query.strip_prefix('?').unwrap_or(&query)));
            Ok(Self(url.query_pairs().into_owned().collect()))
        }
    }

    fn append(&mut self, Convert(ref key): Convert<String>, Convert(ref value): Convert<String>) {
        self.0.push((key.clone(), value.clone()));
    }

    fn set(&mut self, Convert(ref key): Convert<String>, Convert(ref value): Convert<String>) {
        let mut matched = false;
        self.0.retain_mut(|(name, current)| {
            if name != key {
                return true;
            }
            if matched {
                return false;
            }
            current.clone_from(value);
            matched = true;
            true
        });
        if !matched {
            self.0.push((key.clone(), value.clone()));
        }
    }

    fn get(&self, Convert(ref key): Convert<String>) -> JsValue {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map_or(JsValue::null(), |(_, value)| {
                js_string!(value.as_str()).into()
            })
    }

    fn get_all(&self, Convert(ref key): Convert<String>) -> Vec<JsString> {
        self.0
            .iter()
            .filter(|(name, _)| name == key)
            .map(|(_, value)| js_string!(value.as_str()))
            .collect()
    }

    #[boa(rename = "toString")]
    fn serialize(&self) -> JsString {
        let mut url = url_for_serialization();
        url.query_pairs_mut().extend_pairs(
            self.0
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        );
        js_string!(url.query().unwrap_or_default())
    }
}

fn url_for_serialization() -> Url {
    Url::parse("https://example.invalid/").expect("fixed structural URL")
}
