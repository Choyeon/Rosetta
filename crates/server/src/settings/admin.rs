//! Legacy form metadata describes the flat values, before group overrides.
use super::*;

type Item = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

const GENERAL: &[Item] = &[
    ("site_name", "站点名称", "text", Some(NAME)),
    (
        "site_description",
        "站点描述",
        "textarea",
        Some(DESCRIPTION),
    ),
    ("site_keywords", "关键词", "text", Some(KEYWORDS)),
    ("site_author", "作者署名", "text", Some(AUTHOR)),
    ("site_logo", "站点标志", "image", None),
    ("site_favicon", "浏览器图标", "image", None),
];
const BOTTOM: &[Item] = &[
    ("footer_text", "页脚文字", "text", Some(FOOTER_TEXT)),
    ("footer_slogan", "标语", "text", None),
    ("copyright_text", "版权说明", "text", None),
    ("icp_number", "备案号", "text", None),
    ("police_icp_number", "公安备案号", "text", None),
];

fn group(name: &str, label: &str, icon: &str, settings: Vec<Value>) -> Value {
    json!({"name":name, "label":label, "description":null, "icon":icon, "settings":settings})
}

fn item(key: &str, label: &str, kind: &str, value: Value, default: Value) -> Value {
    json!({
        "key": key.to_ascii_uppercase(), "label":label, "type":kind, "value":value,
        "default":default, "required":key=="site_name", "description":null,
        "options":null, "placeholder":null, "min_value":null, "max_value":null, "pattern":null
    })
}

impl Stored {
    fn form(&self, s: &Service) -> Value {
        let text = |(key, label, kind, default): Item| {
            let value = self.flat.get(key).map_or_else(
                || {
                    if key == "site_name" {
                        installed_name(s)
                    } else {
                        ""
                    }
                },
                String::as_str,
            );
            item(key, label, kind, json!(value), json!(default))
        };
        let switch = |key: &str, label: &str| {
            item(
                key,
                label,
                "switch",
                json!(self.flag(key)),
                json!(key != "maintenance_mode"),
            )
        };
        let social = fields::SOCIAL
            .iter()
            .map(|&k| text((k, k, "url", None)))
            .collect();
        let features = fields::FEATURES.iter().map(|&k| switch(k, k)).collect();
        let groups = [
            group(
                "basic",
                "基本信息",
                "settings",
                GENERAL.iter().copied().map(text).collect(),
            ),
            group(
                "footer",
                "页脚",
                "layout",
                BOTTOM.iter().copied().map(text).collect(),
            ),
            group("social", "公开链接", "share-2", social),
            group("features", "功能开关", "toggle-left", features),
            group(
                "maintenance",
                "维护",
                "tool",
                vec![switch("maintenance_mode", "维护模式")],
            ),
        ];
        json!({"groups":groups, "last_updated":null})
    }
}

pub(crate) async fn full(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let _guard = s.active_staff_lock(actor, &headers).await?;
    let config = s.seo_config.read(&s.db).await?;
    Ok(Json(config.site.form(&s)))
}

fn writable(key: &str) -> bool {
    // The original POST also accepts two fields absent from the form schema.
    matches!(key, "site_icon" | "site_url" | "maintenance_mode")
        || GENERAL.iter().chain(BOTTOM).any(|item| item.0 == key)
        || fields::SOCIAL.contains(&key)
        || fields::FEATURES.contains(&key)
}

fn changes(payload: Value) -> Result<Fields> {
    let Value::Object(data) = payload else {
        return Err(Failure::Invalid);
    };
    data.into_iter()
        .filter(|(key, _)| writable(key))
        .map(|(key, value)| {
            let flag = fields::flag(&key);
            let text = match value {
                Value::Null if flag => "false".to_owned(),
                Value::Null => String::new(),
                Value::Bool(b) if flag => b.to_string(),
                Value::String(s) if !flag && fields::valid(&key, &s) => s,
                _ => return Err(Failure::Invalid),
            };
            Ok((key.to_ascii_uppercase(), text))
        })
        .collect()
}

pub(crate) async fn update(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>> {
    let fields = changes(payload)?;
    let _guard = s.active_staff_lock(actor, &headers).await?;
    let message = if fields.is_empty() {
        "没有需要更新的设置"
    } else {
        s.save_config(&fields).await?;
        "设置已保存"
    };
    Ok(Json(json!({"success":true, "message":message})))
}
