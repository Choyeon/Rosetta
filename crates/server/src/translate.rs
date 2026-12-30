//! Offline translation. The caller may supply canned MyMemory-shaped
//! responses at router construction, never a transport or an endpoint.
use super::*;
use serde_json::Value;
use std::collections::HashMap;
mod lexicon;

#[derive(Default)]
pub struct Translations(HashMap<(String, String, String), Value>);
impl Translations {
    pub fn insert(&mut self, source: &str, target: &str, text: &str, response: Value) {
        self.0
            .insert((source.into(), target.into(), text.into()), response);
    }
}

pub(super) fn api() -> Router<App> {
    Router::new().route("/api/translate", post(translate))
}

#[derive(Deserialize)]
struct Input {
    text: String,
    #[serde(default = "source")]
    source_lang: String,
    #[serde(default = "targets")]
    target_langs: Vec<String>,
}
fn source() -> String {
    "zh".into()
}
fn targets() -> Vec<String> {
    ["en", "ja", "zh_Hant"].map(String::from).into()
}

async fn translate(
    State(s): State<App>,
    headers: HeaderMap,
    fixtures: Option<Extension<Arc<Translations>>>,
    Json(input): Json<Input>,
) -> Result<Response> {
    let user = s.current(&headers).await?;
    let Input {
        text,
        source_lang,
        target_langs,
    } = input;
    if text.is_empty()
        || text.chars().count() > 10000
        || source_lang.len() > 32
        || target_langs.len() > 64
    {
        return Err(Failure::Invalid);
    }
    if text.trim().is_empty() {
        return Ok((
            Status::BAD_REQUEST,
            Json(json!({"detail":"翻译文本不能为空"})),
        )
            .into_response());
    }
    let mut translations = HashMap::new();
    for target in target_langs {
        if !matches!(target.as_str(), "zh" | "zh_Hant" | "en" | "ja")
            || translations.contains_key(&target)
        {
            continue;
        }
        let result = offline(
            &source_lang,
            &target,
            &text,
            fixtures.as_ref().map(|f| f.0.as_ref()),
        );
        translations.insert(target, result);
    }
    tracing::info!(
        user_id = user.id,
        languages = translations.len(),
        "translate.offline"
    );
    Ok(Json(json!({"translations":translations})).into_response())
}

pub(super) fn offline(
    source: &str,
    target: &str,
    text: &str,
    fixtures: Option<&Translations>,
) -> String {
    if source == target {
        return text.to_owned();
    }
    if let Some(value) = fixtures
        .and_then(|f| f.0.get(&(source.into(), target.into(), text.into())))
        .filter(|r| r["responseStatus"] == 200)
        .and_then(|r| r["responseData"]["translatedText"].as_str())
        .filter(|t| !t.is_empty() && *t != text)
    {
        return value.to_owned();
    }
    let mut result = text.to_owned();
    for &(from, to) in lexicon::words(target) {
        if result.contains(from) {
            result = result.replace(from, to);
        }
    }
    result
}
