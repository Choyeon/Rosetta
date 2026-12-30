//! Strict metadata-only subset of the old theme manifest and Customizer schema.
use super::*;
use serde_json::Map;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub slug: String,
    pub name: String,
    pub version: String,
    #[serde(default = "format_version")]
    pub manifest_version: String,
    #[serde(default = "minimum")]
    pub requires_rosetta: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub author_name: Option<String>,
    #[serde(default)]
    pub parent_theme: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub screenshot_urls: Vec<String>,
    #[serde(default)]
    stylesheet: Option<String>,
    #[serde(default)]
    pub mods_schema: Option<Schema>,
}

fn format_version() -> String {
    "1.0".into()
}
fn minimum() -> String {
    ">=1.0.0".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Schema {
    #[serde(rename = "type")]
    kind: String,
    properties: BTreeMap<String, Property>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Property {
    #[serde(rename = "type")]
    kind: String,
    default: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minimum: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    maximum: Option<i64>,
    #[serde(rename = "enum", default, skip_serializing_if = "Option::is_none")]
    choices: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
}

pub(super) fn slug(s: &str) -> bool {
    (3..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !matches!(s, "market" | "scan")
}
fn plain(s: &str, limit: usize) -> bool {
    s.len() <= limit
        && !s.contains(['<', '>', '\\', '/'])
        && !s.chars().any(char::is_control)
        && !s.to_ascii_lowercase().contains("javascript:")
}
pub(super) fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut out = [0; 3];
    for n in &mut out {
        let x = parts.next()?;
        if !x.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        *n = x.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

fn valid(key: &str, v: &Value) -> bool {
    match key {
        "accent_color" | "primary_color" => v.as_str().is_some_and(|s| {
            s.is_empty()
                || (s.len() == 7
                    && s.starts_with('#')
                    && s[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        }),
        "layout_width" => v.as_i64().is_some_and(|n| (640..=1200).contains(&n)),
        "posts_per_row" => v.as_i64().is_some_and(|n| (1..=6).contains(&n)),
        "show_sidebar" | "show_avatar" | "show_author_box" | "show_related_posts" => v.is_boolean(),
        "sidebar_position" => matches!(v.as_str(), Some("left" | "right")),
        "hero_title" | "hero_subtitle" | "footer_text" => v.as_str().is_some_and(|s| plain(s, 240)),
        _ => false,
    }
}
impl Property {
    fn accepts(&self, key: &str, v: &Value) -> bool {
        valid(key, v)
            && match self.kind.as_str() {
                "integer" => v.as_i64().is_some_and(|n| {
                    self.minimum.is_none_or(|m| n >= m) && self.maximum.is_none_or(|m| n <= m)
                }),
                "string" => v.as_str().is_some_and(|s| {
                    self.choices
                        .as_ref()
                        .is_none_or(|c| c.iter().any(|x| x == s))
                }),
                "boolean" => v.is_boolean(),
                _ => false,
            }
    }
    fn well_formed(&self, key: &str) -> bool {
        self.accepts(key, &self.default)
            && (self.kind == "integer" || (self.minimum.is_none() && self.maximum.is_none()))
            && self.choices.as_ref().is_none_or(|all| {
                self.kind == "string"
                    && all.len() <= 12
                    && all.iter().all(|x| valid(key, &json!(x)))
            })
            && self
                .format
                .as_deref()
                .is_none_or(|s| s == "color" && matches!(key, "accent_color" | "primary_color"))
    }
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Outcome<Self> {
        let invalid = bad("MANIFEST_INVALID");
        if bytes.len() > 16384 {
            return Err(invalid);
        }
        let m: Self = serde_json::from_slice(bytes).map_err(|_| invalid)?;
        if !slug(&m.slug)
            || m.name.trim().is_empty()
            || !plain(&m.name, 100)
            || version(&m.version).is_none()
            || m.manifest_version != "1.0"
            || m.stylesheet.as_deref().is_some_and(|s| s != "style.css")
            || m.description.as_deref().is_some_and(|s| !plain(s, 500))
            || m.author_name.as_deref().is_some_and(|s| !plain(s, 80))
            || m.parent_theme
                .as_deref()
                .is_some_and(|s| !slug(s) || s == m.slug)
            || m.tags.len() > 12
            || m.tags.iter().any(|t| !plain(t, 48))
            || m.screenshot_urls.len() > 1
            || m.screenshot_urls.iter().any(|s| s != "screenshot.png")
            || m.mods_schema.as_ref().is_some_and(|s| {
                s.kind != "object" || s.properties.iter().any(|(k, p)| !p.well_formed(k))
            })
            || m.encoded().len() > 16384
        {
            return Err(invalid);
        }
        let required = m
            .requires_rosetta
            .strip_prefix(">=")
            .and_then(version)
            .ok_or(invalid)?;
        if Some(required) > version(env!("CARGO_PKG_VERSION")) {
            return Err(conflict("THEME_INCOMPATIBLE"));
        }
        Ok(m)
    }

    pub fn encoded(&self) -> String {
        serde_json::to_string(self).expect("serializable manifest")
    }

    pub fn mods(&self, stored: &str, patch: Option<&Value>) -> Outcome<Value> {
        let old: Value = serde_json::from_str(stored).unwrap_or_default();
        let change = patch
            .map(|x| x.as_object().ok_or(invalid("THEME_MODS_INVALID")))
            .transpose()?;
        let mut result = Map::new();
        if let Some(schema) = &self.mods_schema {
            for (key, prop) in &schema.properties {
                let value = if let Some(value) = change.and_then(|c| c.get(key)) {
                    if !prop.accepts(key, value) {
                        return Err(bad("MODS_SCHEMA_VIOLATION"));
                    }
                    value
                } else {
                    old.get(key)
                        .filter(|v| prop.accepts(key, v))
                        .unwrap_or(&prop.default)
                };
                result.insert(key.clone(), value.clone());
            }
        }
        Ok(Value::Object(result))
    }
}

fn sample(slug: &str, name: &str, version: &str, color: &str, width: u32) -> Manifest {
    let data = json!({"slug":slug,"name":name,"version":version,"description":"Offline sample","author_name":"Rosetta",
    "tags":["offline"],"stylesheet":"style.css","mods_schema":{"type":"object","properties":{
        "accent_color":{"type":"string","format":"color","default":color},
        "primary_color":{"type":"string","format":"color","default":"#233143"},
        "layout_width":{"type":"integer","minimum":640,"maximum":1200,"default":width},
        "show_sidebar":{"type":"boolean","default":true},
        "sidebar_position":{"type":"string","enum":["left","right"],"default":"right"},
        "posts_per_row":{"type":"integer","minimum":1,"maximum":6,"default":3}
    }}});
    Manifest::parse(data.to_string().as_bytes()).expect("valid built-in observation")
}
pub(super) fn local() -> [Manifest; 2] {
    [
        sample("linen-day", "Linen Day", "1.2.0", "#954426", 1080),
        sample("cedar-ink", "Cedar Ink", "1.0.0", "#176657", 880),
    ]
}
pub(super) fn market() -> [Manifest; 2] {
    [
        sample("linen-day", "Linen Day", "1.0.0", "#954426", 960),
        sample("mist-blue", "Mist Blue", "2.0.1", "#384E92", 1040),
    ]
}
