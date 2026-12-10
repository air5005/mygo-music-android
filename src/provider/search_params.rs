use boa_engine::{
    Context, JsData, JsResult, JsString, JsValue, NativeFunction, boa_class,
    class::Class,
    js_string,
    object::{
        JsObject,
        builtins::{JsArray, JsWeakMap},
    },
    property::{PropertyDescriptor, PropertyKey},
    value::Convert,
};
use boa_gc::{Finalize, Trace};
use boa_runtime::url::Url as BoaUrl;
use reqwest::Url;

type Pairs = Vec<(String, String)>;

#[derive(Debug, Trace, Finalize)]
enum Query {
    Standalone(Pairs),
    Attached(JsObject<BoaUrl>),
}

#[derive(Debug, JsData, Trace, Finalize)]
struct SearchParams(Query);

pub(super) fn register(context: &mut Context) -> JsResult<()> {
    context.register_global_class::<SearchParams>()?;
    let url = context.global_object().get(js_string!("URL"), context)?;
    let prototype = url
        .as_object()
        .ok_or_else(|| super::host::error("URL is unavailable"))?
        .get(js_string!("prototype"), context)?;
    let prototype = prototype
        .as_object()
        .ok_or_else(|| super::host::error("URL prototype is unavailable"))?;
    // Boa provides URL parsing, but its searchParams property currently throws.
    let getter = NativeFunction::from_copy_closure_with_captures(
        |this, _, cache, context| {
            let url = this
                .as_object()
                .and_then(|object| object.downcast::<BoaUrl>().ok())
                .ok_or_else(|| super::host::error("Expected a URL"))?;
            let identity = url.clone().upcast();
            let value = cache.get(&identity, context)?;
            if !value.is_undefined() {
                return Ok(value);
            }
            let value: JsValue =
                SearchParams::from_data(SearchParams(Query::Attached(url)), context)?.into();
            cache.set(&identity, value.clone(), context)?;
            Ok(value)
        },
        JsWeakMap::new(context),
    )
    .to_js_function(context.realm());
    prototype.define_property_or_throw(
        js_string!("searchParams"),
        PropertyDescriptor::builder()
            .get(getter)
            .enumerable(true)
            .configurable(true)
            .build(),
        context,
    )?;
    Ok(())
}

impl SearchParams {
    fn with_pairs<R>(&self, action: impl FnOnce(&[(String, String)]) -> R) -> R {
        match &self.0 {
            Query::Standalone(pairs) => action(pairs),
            Query::Attached(object) => {
                let url = Url::from(object.borrow().data().clone());
                let pairs: Pairs = url.query_pairs().into_owned().collect();
                action(&pairs)
            }
        }
    }

    fn edit(&mut self, action: impl FnOnce(&mut Pairs)) {
        match &mut self.0 {
            Query::Standalone(pairs) => action(pairs),
            Query::Attached(object) => {
                let mut data = object.borrow_mut();
                let mut url = Url::from(data.data().clone());
                let mut pairs: Pairs = url.query_pairs().into_owned().collect();
                action(&mut pairs);
                url.set_query(None);
                if !pairs.is_empty() {
                    url.query_pairs_mut().extend_pairs(pairs);
                }
                *data.data_mut() = url.into();
            }
        }
    }
}

#[boa_class(rename = "URLSearchParams")]
#[boa(rename_all = "camelCase")]
impl SearchParams {
    #[boa(constructor)]
    fn new(init: Option<JsValue>, context: &mut Context) -> JsResult<Self> {
        let Some(init) = init.filter(|value| !value.is_null_or_undefined()) else {
            return Ok(Self(Query::Standalone(Vec::new())));
        };
        if let Some(object) = init.as_object() {
            if let Some(params) = object.downcast_ref::<Self>() {
                return Ok(Self(Query::Standalone(params.with_pairs(<[_]>::to_vec))));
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
                return Ok(Self(Query::Standalone(pairs)));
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
            Ok(Self(Query::Standalone(pairs)))
        } else {
            let query = init.to_string(context)?.to_std_string_escaped();
            let mut url = url_for_serialization();
            url.set_query(Some(query.strip_prefix('?').unwrap_or(&query)));
            Ok(Self(Query::Standalone(
                url.query_pairs().into_owned().collect(),
            )))
        }
    }

    fn append(&mut self, Convert(ref key): Convert<String>, Convert(ref value): Convert<String>) {
        self.edit(|pairs| pairs.push((key.clone(), value.clone())));
    }

    fn set(&mut self, Convert(ref key): Convert<String>, Convert(ref value): Convert<String>) {
        self.edit(|pairs| {
            let mut matched = false;
            pairs.retain_mut(|(name, current)| {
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
                pairs.push((key.clone(), value.clone()));
            }
        });
    }

    fn delete(&mut self, Convert(ref key): Convert<String>) {
        self.edit(|pairs| pairs.retain(|(name, _)| name != key));
    }

    fn get(&self, Convert(ref key): Convert<String>) -> JsValue {
        self.with_pairs(|pairs| {
            pairs
                .iter()
                .find(|(name, _)| name == key)
                .map_or(JsValue::null(), |(_, value)| {
                    js_string!(value.as_str()).into()
                })
        })
    }

    fn get_all(&self, Convert(ref key): Convert<String>) -> Vec<JsString> {
        self.with_pairs(|pairs| {
            pairs
                .iter()
                .filter(|(name, _)| name == key)
                .map(|(_, value)| js_string!(value.as_str()))
                .collect()
        })
    }

    fn entries(&self, context: &mut Context) -> JsResult<JsValue> {
        let pairs = self.with_pairs(|pairs| {
            pairs
                .iter()
                .map(|(key, value)| {
                    JsArray::from_iter(
                        [
                            js_string!(key.as_str()).into(),
                            js_string!(value.as_str()).into(),
                        ],
                        context,
                    )
                    .into()
                })
                .collect::<Vec<JsValue>>()
        });
        let list = JsArray::from_iter(pairs, context);
        let values = list.get(js_string!("values"), context)?;
        let values = values
            .as_callable()
            .ok_or_else(|| super::host::error("Array iterator is unavailable"))?;
        values.call(&list.into(), &[], context)
    }

    #[boa(rename = "toString")]
    fn serialize(&self) -> JsString {
        let mut url = url_for_serialization();
        self.with_pairs(|pairs| {
            url.query_pairs_mut().extend_pairs(pairs);
        });
        js_string!(url.query().unwrap_or_default())
    }
}

fn url_for_serialization() -> Url {
    Url::parse("https://example.invalid/").expect("fixed structural URL")
}

#[cfg(test)]
mod tests {
    use super::*;
    use boa_engine::Source;

    #[test]
    fn url_search_params_are_linked_in_both_directions() {
        let mut context = Context::default();
        boa_runtime::url::Url::register(None, &mut context).unwrap();
        register(&mut context).unwrap();
        let value = context.eval(Source::from_bytes(r#"
            const url = new URL('/api/search?keyword=old&keyword=again', 'https://example.invalid');
            const params = url.searchParams;
            params.set('keyword', '中文 音乐');
            params.append('offset', '20');
            if (url.search !== '?keyword=%E4%B8%AD%E6%96%87+%E9%9F%B3%E4%B9%90&offset=20') throw 'set did not update URL';
            if (url.searchParams !== params) throw 'query object identity changed';
            if ([...params.entries()].length !== 2) throw 'entries did not return an iterator';
            const copy = new URLSearchParams(params);
            url.search = '?q=next';
            if (params.get('q') !== 'next' || copy.get('q') !== null) throw 'URL did not update attached query';
            params.delete('q');
            url.href;
        "#)).unwrap();
        assert_eq!(
            value.as_string().unwrap().to_std_string_escaped(),
            "https://example.invalid/api/search"
        );
    }
}
