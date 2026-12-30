//! The public and staff views share committed rows with SEO, but not their projections.
mod admin;
mod basic;
mod fields;
mod switches;

use super::*;
pub(super) use admin::{full, update};
pub(super) use basic::patch_basic;
use serde_json::Value;
use std::collections::BTreeMap;
pub(super) use switches::Group;

type Fields = BTreeMap<String, String>;
type Mapping = &'static [(&'static str, &'static str)];

const BASIC: Mapping = &[
    ("site_name", "site_name"),
    ("subtitle", "site_subtitle"),
    ("description", "site_description"),
    ("keywords", "site_keywords"),
    ("site_url", "site_url"),
    ("logo", "site_logo"),
    ("icp_number", "icp_number"),
];
const FOOTER: Mapping = &[
    ("text", "footer_text"),
    ("slogan", "footer_slogan"),
    ("copyright", "copyright_text"),
    ("icp_number", "icp_number"),
    ("police_icp_number", "police_icp_number"),
];
const APPEARANCE: Mapping = &[
    ("primary_color", "theme_primary"),
    ("accent_color", "theme_accent"),
];
const SEO: Mapping = &[
    ("default_description", "site_description"),
    ("default_keywords", "site_keywords"),
    ("og_image", "default_og_image"),
];

const NAME: &str = "Rosetta Blog";
const AUTHOR: &str = "Rosetta Team";
const FOOTER_TEXT: &str = "Powered by Rosetta";
const DESCRIPTION: &str = "Rosetta开源博客系统";
const KEYWORDS: &str = "Rosetta, Rust, Blog";
const SLOGAN: &str = "Share knowledge, inspire creativity";

pub(crate) struct Stored {
    flat: Fields,
    basic: Fields,
    footer: Fields,
    appearance: Fields,
    features: serde_json::Map<String, Value>,
    comments: serde_json::Map<String, Value>,
}

fn object(rows: &[(String, String)], name: &str) -> serde_json::Map<String, Value> {
    let raw = rows
        .iter()
        .find(|(k, _)| k == name)
        .or_else(|| rows.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)));
    raw.and_then(|(_, v)| serde_json::from_str(v).ok())
        .unwrap_or_default()
}

fn group_row(rows: &[(String, String)], name: &str, keys: Mapping) -> Fields {
    let values = object(rows, name);
    keys.iter()
        .filter_map(|&(key, field)| {
            let text = values.get(key)?.as_str()?;
            fields::valid(field, text).then(|| (key.into(), text.into()))
        })
        .collect()
}

// Initialize the shared SEO view before comparing PATCH changes. Otherwise
// clearing a legacy-only value would compare equal to the empty v45 default.
pub(super) fn legacy_seo(rows: &[(String, String)]) -> Fields {
    let mut group = group_row(rows, "seo", SEO);
    for (key, _) in rows {
        group.remove(key);
    }
    group
}

fn installed_name(s: &Service) -> &str {
    s.site
        .get()
        .map(String::as_str)
        .filter(|name| !name.trim().is_empty() && fields::valid("site_name", name))
        .unwrap_or(NAME)
}

impl Stored {
    pub(crate) fn from_rows(rows: &[(String, String)]) -> Self {
        let mut flat = Fields::new();
        for (key, value) in rows {
            // This lowercase key belongs to the article SEO group. Only
            // DEFAULT_OG_IMAGE is the flat site setting.
            if key == "default_og_image" {
                continue;
            }
            let name = key.to_ascii_lowercase();
            if fields::valid(&name, value) {
                // Current uppercase writes take precedence over old OOBE seeds.
                if *key == name.to_ascii_uppercase() {
                    flat.insert(name, value.clone());
                } else {
                    flat.entry(name).or_insert_with(|| value.clone());
                }
            }
        }
        Self {
            flat,
            basic: basic::overrides(rows),
            footer: group_row(rows, "footer", FOOTER),
            appearance: group_row(rows, "appearance", APPEARANCE),
            features: Group::Features.load(rows),
            comments: Group::Comments.load(rows),
        }
    }

    fn flag(&self, key: &str) -> bool {
        self.flat.get(key).map_or(key != "maintenance_mode", |v| {
            v.eq_ignore_ascii_case("true")
        })
    }

    fn project(&self, s: &Service, snapshot: &seo::config::Snapshot) -> Value {
        let name = installed_name(s);
        let flat = |key: &str| self.flat.get(key).map(String::as_str);
        let filled = |key: &str| flat(key).filter(|v| !v.is_empty());
        let mut data = json!({
            "site_name": filled("site_name").unwrap_or(name),
            "site_description": filled("site_description").unwrap_or(DESCRIPTION),
            "site_keywords": flat("site_keywords").unwrap_or(KEYWORDS),
            "site_author": filled("site_author").unwrap_or(AUTHOR),
            "site_subtitle": flat("site_subtitle").unwrap_or(""),
            "site_url": flat("site_url").unwrap_or(""),
            "footer_text": flat("footer_text").or(Some(FOOTER_TEXT)).filter(|v| !v.is_empty()),
            "footer_slogan": flat("footer_slogan").or(Some(SLOGAN)).filter(|v| !v.is_empty()),
            "theme_primary": filled("theme_primary").unwrap_or("#0073A8"),
            "theme_accent": filled("theme_accent").unwrap_or("#00AEFF"),
        });
        for &field in fields::FEATURES
            .iter()
            .chain(&["enable_bing_wallpaper", "maintenance_mode"])
        {
            data[field] = json!(self.flag(field));
        }
        // Both RSS names start from the same flat key, before per-key overrides.
        data["enable_rss"] = data["enable_rss_feed"].clone();
        for (field, enabled) in &self.features {
            if data.get(field).is_some() {
                data[field] = enabled.clone();
            }
        }
        if let Some(enabled) = self.comments.get("enable") {
            data["enable_comments"] = enabled.clone();
        }
        for &field in [
            "site_logo",
            "site_favicon",
            "site_icon",
            "default_og_image",
            "copyright_text",
            "icp_number",
            "police_icp_number",
        ]
        .iter()
        .chain(fields::SOCIAL)
        {
            data[field] = json!(filled(field));
        }
        for &(key, field) in BASIC {
            if let Some(value) = self.basic.get(key) {
                match key {
                    "site_name" | "description" | "site_url" | "logo" if value.is_empty() => {
                        continue;
                    }
                    "icp_number" if value.is_empty() => data[field] = Value::Null,
                    _ => data[field] = json!(value),
                }
            }
        }
        for &(key, field) in SEO {
            let value = snapshot.setting(key);
            if !value.is_empty() && fields::valid(field, value) {
                data[field] = json!(value);
            }
        }
        for &(key, field) in APPEARANCE {
            if let Some(value) = self.appearance.get(key) {
                data[field] = json!(value);
            }
        }
        for &(key, field) in FOOTER {
            if let Some(value) = self.footer.get(key) {
                match key {
                    "icp_number" if value.is_empty() || !data[field].is_null() => continue,
                    "police_icp_number" if value.is_empty() => data[field] = Value::Null,
                    _ => data[field] = json!(value),
                }
            }
        }
        data
    }
}

pub(super) async fn public(State(s): State<App>) -> Result<Json<Value>> {
    let snapshot = s.seo_config.read(&s.db).await?;
    Ok(Json(snapshot.site.project(&s, &snapshot)))
}
