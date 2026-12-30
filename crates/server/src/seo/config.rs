//! Only public, validated metadata crosses the boundary from storage.
use super::*;
use crate::settings::Group;
use serde_json::Value;
use std::{collections::BTreeMap, time::Instant};

type Fields = BTreeMap<String, String>;
const CONFIG_TTL: Duration = Duration::from_secs(3600);

const DEFAULT_ROBOTS: &str = "User-agent: *\nAllow: /";
const GROUP_DEFAULTS: &[(&str, &str)] = &[
    ("default_title", ""),
    ("default_description", ""),
    ("default_keywords", ""),
    ("og_image", ""),
    ("default_og_image", "/og-default.png"),
    ("twitter_handle", ""),
    ("robots_txt", DEFAULT_ROBOTS),
];

const PUBLIC_KEYS: &[&str] = &[
    "SEO_TITLE",
    "SEO_DESCRIPTION",
    "SEO_KEYWORDS",
    "SEO_AUTHOR",
    "SEO_IMAGE",
    "SEO_ROBOTS",
    "SEO_CANONICAL",
    "SEO_OG_SITE_NAME",
    "SEO_TWITTER_SITE",
    "SEO_STRUCTURED_DATA",
];

fn public_url(value: &str) -> bool {
    if value.contains(['@', '\\', '?', '#']) || value.chars().any(char::is_whitespace) {
        return false;
    }
    if value.starts_with('/') {
        return !value.starts_with("//");
    }
    // Require an explicit authority, since URL parsers also accept "https:relative".
    value
        .split_once("://")
        .is_some_and(|(_, rest)| !rest.starts_with('/'))
        && Url::parse(value).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

fn text(value: &str) -> bool {
    !value.contains(['<', '>', '@'])
        && !value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

// JSON-LD is returned as text, never evaluated or inserted into HTML. Check
// decoded keys and values too, including escapes and nested graph entries.
fn public_graph(value: &Value) -> bool {
    match value {
        Value::Array(nodes) => nodes.iter().all(public_graph),
        Value::Object(obj) => obj.iter().all(|(key, item)| match key.as_str() {
            "@graph" | "publisher" | "author" | "mainEntityOfPage" => public_graph(item),
            "@context" | "@id" | "url" | "image" | "logo" => {
                item.as_str().is_some_and(|s| text(s) && public_url(s))
            }
            "@type" | "name" | "headline" | "description" | "inLanguage" => {
                item.as_str().is_some_and(text)
            }
            _ => false,
        }),
        _ => false,
    }
}

fn valid(key: &str, value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.len() > 16384 {
        return false;
    }
    match key {
        "SEO_STRUCTURED_DATA" => {
            serde_json::from_str::<Value>(value).is_ok_and(|v| public_graph(&v))
        }
        "SEO_TWITTER_SITE" | "twitter_handle" => {
            let handle = value.strip_prefix('@').unwrap_or(value);
            (1..=15).contains(&handle.len())
                && handle
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        }
        "SEO_IMAGE" | "SEO_CANONICAL" | "og_image" | "default_og_image" => {
            text(value) && public_url(value)
        }
        "SEO_ROBOTS" | "robots_txt" => text(value),
        _ => value.len() <= 4096 && text(value),
    }
}

pub(crate) struct Snapshot {
    public: Fields,
    group: Fields,
    pub(crate) site: settings::Stored,
}

impl Snapshot {
    pub(crate) fn setting(&self, key: &str) -> &str {
        self.group.get(key).map_or("", String::as_str)
    }

    pub(super) fn image(&self, base: &str) -> String {
        match self.setting("default_og_image") {
            "" => format!("{base}/og-default.png"),
            path if path.starts_with('/') => format!("{base}{path}"),
            url => url.to_owned(),
        }
    }

    fn from_rows(rows: Vec<(String, String)>) -> Self {
        let site = settings::Stored::from_rows(&rows);
        let mut public = Fields::new();
        let mut group: Fields = GROUP_DEFAULTS
            .iter()
            .map(|&(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        group.extend(settings::legacy_seo(&rows));
        for (key, value) in rows {
            if PUBLIC_KEYS.contains(&key.as_str()) && valid(&key, &value) {
                public.insert(key, value);
            } else if let Some(field) = group.get_mut(&key)
                && valid(&key, &value)
            {
                *field = value;
            }
        }
        Self {
            public,
            group,
            site,
        }
    }
}

#[derive(Default)]
pub(crate) struct ConfigCache {
    entry: Mutex<Option<(Instant, Arc<Snapshot>)>>,
    // The synchronous page renderer cannot await the snapshot lock.
    rss_hidden: std::sync::atomic::AtomicBool,
}

impl ConfigCache {
    pub(crate) fn show_rss(&self) -> bool {
        !self.rss_hidden.load(Ordering::Acquire)
    }

    fn publish(
        &self,
        entry: &mut Option<(Instant, Arc<Snapshot>)>,
        rows: Vec<(String, String)>,
    ) -> Arc<Snapshot> {
        let data = Arc::new(Snapshot::from_rows(rows));
        self.rss_hidden
            .store(!data.site.rss_enabled(), Ordering::Release);
        *entry = Some((Instant::now(), Arc::clone(&data)));
        data
    }

    pub(crate) async fn read(&self, db: &Database) -> Result<Arc<Snapshot>> {
        let mut entry = self.entry.lock().await;
        if let Some((stamp, data)) = &*entry
            && stamp.elapsed() < CONFIG_TTL
        {
            return Ok(Arc::clone(data));
        }
        Ok(self.publish(&mut entry, db.seo_settings().await?))
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Flat,
    Group,
}

fn changes(payload: Value, scope: Scope) -> Result<Fields> {
    let Value::Object(data) = payload else {
        return Err(Failure::Invalid);
    };
    data.into_iter()
        .filter(|(key, _)| match scope {
            Scope::Flat => PUBLIC_KEYS.contains(&key.as_str()),
            Scope::Group => GROUP_DEFAULTS.iter().any(|(k, _)| k == key),
        })
        .map(|(key, value)| {
            let text = match value {
                Value::Null if matches!(scope, Scope::Flat) => String::new(),
                Value::String(s) if valid(&key, &s) => s,
                _ => return Err(Failure::Invalid),
            };
            Ok((key, text))
        })
        .collect()
}

impl Service {
    pub(crate) async fn save_config(&self, fields: &Fields) -> Result<Arc<Snapshot>> {
        if fields.is_empty() {
            return self.seo_config.read(&self.db).await;
        }
        // Hold the same lock as a cold reader across commit. A cancelled
        // write leaves an empty cache, never a stale copy of the old rows.
        let mut entry = self.seo_config.entry.lock().await;
        *entry = None;
        let rows = self.db.save_seo_settings(fields).await?;
        let data = self.seo_config.publish(&mut entry, rows);
        if fields
            .keys()
            .any(|key| key == "features.enable_rss" || key.starts_with("comments."))
        {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
        self.sitemap_generation.fetch_add(1, Ordering::AcqRel);
        Ok(data)
    }
}

pub(crate) async fn update(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>> {
    let fields = changes(payload, Scope::Flat)?;
    let _guard = s.active_staff_lock(actor, &headers).await?;
    let data = s.save_config(&fields).await?;
    Ok(Json(
        json!({"success":true,"message":"SEO 配置已更新","data":data.public}),
    ))
}

pub(crate) async fn all_settings(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let _guard = s.active_staff_lock(actor, &headers).await?;
    let data = s.seo_config.read(&s.db).await?;
    Ok(Json(
        json!({"groups":{"basic":data.site.basic_view(&s),"seo":data.group,
            "features":Group::Features.view(&data.site), "comments":Group::Comments.view(&data.site)}}),
    ))
}

pub(crate) async fn public_settings(State(s): State<App>) -> Result<Json<Value>> {
    let data = s.seo_config.read(&s.db).await?;
    // Keep this projection independent of new administrator settings.
    Ok(Json(json!({"groups":{"basic":data.site.public_basic(&s),
        "features":Group::Features.view(&data.site), "comments":Group::Comments.view(&data.site),
        "seo":{
        "default_title":data.setting("default_title"),
        "default_description":data.setting("default_description"),
        "default_keywords":data.setting("default_keywords"),
        "og_image":data.setting("og_image"),
        "default_og_image":data.setting("default_og_image"),
        "twitter_handle":data.setting("twitter_handle"),
        "robots_txt":data.setting("robots_txt"),
    }}})))
}

pub(crate) async fn patch(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Path(group): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Response> {
    if group == "basic" {
        return settings::patch_basic(s, actor, headers, payload).await;
    }
    if let Some(switches) = Group::parse(&group) {
        return switches.patch(s, actor, headers, payload).await;
    }
    if group != "seo" {
        return Err(Failure::Missing);
    }
    if !payload.is_object() {
        return Ok((Status::BAD_REQUEST, Failure::Invalid).into_response());
    }
    let mut fields = changes(payload, Scope::Group)?;
    let _guard = s.active_staff_lock(actor, &headers).await?;
    let before = s.seo_config.read(&s.db).await?;
    fields.retain(|name, value| before.group.get(name) != Some(value));
    let data = s.save_config(&fields).await?;
    let changed: Vec<_> = fields.keys().collect();
    Ok(
        Json(json!({"success":true,"group":group,"data":data.group,"changed":changed}))
            .into_response(),
    )
}

pub(crate) async fn group(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Path(group): Path<String>,
) -> Result<Json<Value>> {
    let switches = Group::parse(&group);
    if switches.is_none() && !matches!(group.as_str(), "seo" | "basic") {
        return Err(Failure::Missing);
    }
    let _guard = s.active_staff_lock(actor, &headers).await?;
    let data = s.seo_config.read(&s.db).await?;
    if let Some(switches) = switches {
        return Ok(Json(
            json!({"group":group,"data":switches.view(&data.site)}),
        ));
    }
    if group == "basic" {
        return Ok(Json(json!({"group":group,"data":data.site.basic_view(&s)})));
    }
    Ok(Json(json!({"group":group,"data":data.group})))
}

pub(crate) async fn get(State(s): State<App>) -> Result<Response> {
    let data = s.seo_config.read(&s.db).await?;
    Ok(Json(&data.public).into_response())
}

pub(crate) async fn robots(State(s): State<App>) -> Result<Response> {
    let data = s.seo_config.read(&s.db).await?;
    // The old settings form persists this two-line placeholder even when
    // editing an unrelated field. It must never erase the service defaults.
    let custom = data.setting("robots_txt").trim();
    let body = if custom.is_empty() || custom.lines().eq(DEFAULT_ROBOTS.lines()) {
        data.public
            .get("SEO_ROBOTS")
            .filter(|v| !v.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| feeds::robots(&s.base, data.site.sitemap_enabled()))
    } else {
        custom.to_owned()
    };
    Ok((
        [(header::CACHE_CONTROL, "public, max-age=0, must-revalidate")],
        body,
    )
        .into_response())
}
