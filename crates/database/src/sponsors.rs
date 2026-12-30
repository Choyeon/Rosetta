//! Read the donation group and its legacy fallback in a single snapshot.
//! Only public fields leave this module.
use super::{Backend, Database};
use crate::search_placeholders::{LANGS, Translations};
use anyhow::Result;
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub struct Donor {
    pub name: String,
    pub avatar: String,
    pub amount: String,
    pub date: String,
}
pub struct Method {
    pub name: Translations,
    pub note: Translations,
}
pub struct Donate {
    pub title: Translations,
    pub description: Translations,
    pub methods: Vec<Method>,
    pub sponsors: Vec<Donor>,
}

fn translations(value: &Value) -> Translations {
    if let Some(text) = value.as_str() {
        return Translations::from([("zh".into(), text.to_owned())]);
    }
    LANGS
        .into_iter()
        .filter_map(|key| value[key].as_str().map(|s| (key.into(), s.into())))
        .collect()
}

fn enabled(group: &Value, key: &str) -> bool {
    match group.get(key) {
        None => true,
        Some(Value::Bool(v)) => *v,
        Some(Value::String(v)) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        ),
        Some(v) => v.as_u64() == Some(1),
    }
}

impl Database {
    pub async fn donations(&self) -> Result<Donate> {
        let rows: Vec<(String, String)> = with_pool!(self, |pool| {
            sqlx::query_as(
                "SELECT name,value FROM seo_settings WHERE name IN ('donate','SPONSORS')",
            )
            .fetch_all(pool)
            .await?
        });
        let read = |key: &str| {
            rows.iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, raw)| serde_json::from_str::<Value>(raw).ok())
                .unwrap_or_default()
        };
        let group = read("donate");
        let mut result = Donate {
            title: translations(&group["title"]),
            description: translations(&group["description"]),
            methods: Vec::new(),
            sponsors: Vec::new(),
        };
        if !enabled(&group, "enable") {
            return Ok(result);
        }
        if let Some(methods) = group["methods"].as_array() {
            for m in methods {
                let name = translations(&m["name"]);
                let note = translations(&m["note"]);
                if !name.is_empty() || !note.is_empty() {
                    result.methods.push(Method { name, note });
                }
            }
        }
        if !enabled(&group, "show_sponsors_list") {
            return Ok(result);
        }
        let fallback = read("SPONSORS");
        let items = group["sponsors"]
            .as_array()
            .filter(|v| !v.is_empty())
            .or_else(|| fallback.as_array());
        for item in items.into_iter().flatten() {
            let Some(name) = item["name"].as_str().filter(|s| !s.trim().is_empty()) else {
                continue;
            };
            let string = |key: &str| item[key].as_str().unwrap_or_default().to_owned();
            result.sponsors.push(Donor {
                name: name.into(),
                avatar: string("avatar"),
                amount: match &item["amount"] {
                    Value::Number(n) => n.to_string(),
                    _ => string("amount"),
                },
                date: string("date"),
            });
        }
        Ok(result)
    }
}
