//! Offline, per-application Bing and avatar responses. Supply an
//! Extension<Arc<Fixtures>> when constructing a synthetic router.
use super::*;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use time::{Date, OffsetDateTime, macros::format_description};
mod batch;
pub(super) use batch::wallpapers as media_wallpapers;

pub struct Fixtures {
    markets: HashMap<String, Vec<Value>>,
    images: HashMap<String, avatar::Image>,
    positive: Cache<String, Value>,
    empty: Cache<String, Value>,
    image_cache: Cache<String, avatar::Image>,
    batch: batch::Responses,
}

impl Default for Fixtures {
    fn default() -> Self {
        Self {
            markets: HashMap::new(),
            images: HashMap::new(),
            batch: batch::Responses::default(),
            positive: Cache::builder()
                .max_capacity(128)
                .time_to_live(Duration::from_secs(3600))
                .build(),
            empty: Cache::builder()
                .max_capacity(64)
                .time_to_live(Duration::from_secs(60))
                .build(),
            image_cache: Cache::builder()
                .max_capacity(64)
                .time_to_live(Duration::from_secs(2592000))
                .build(),
        }
    }
}
impl Fixtures {
    pub fn insert_market(&mut self, market: &str, response: Value) {
        if let Some(images) = response["images"].as_array() {
            self.markets
                // The media batch route can skip seven and return fifteen.
                // The archive and daily endpoints retain their eight-day cap.
                .insert(market.into(), images.iter().take(22).cloned().collect());
        }
    }
    pub fn insert_image(&mut self, url: &str, mime: &str, bytes: Bytes) -> bool {
        let Some(key) = avatar::allowed(url, true).or_else(|| avatar::allowed(url, false)) else {
            return false;
        };
        let Some(image) = avatar::Image::checked(mime, bytes) else {
            return false;
        };
        self.images.insert(key, image);
        true
    }
    pub(super) async fn image(&self, key: &str) -> Option<avatar::Image> {
        if let Some(v) = self.image_cache.get(key).await {
            return Some(v);
        }
        let image = self.images.get(key)?.clone();
        self.image_cache.insert(key.into(), image.clone()).await;
        Some(image)
    }
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/media/avatar", get(avatar::avatar))
        .route("/api/bing/image", get(avatar::image))
        .route("/api/bing/wallpaper", get(wallpaper))
        .route("/api/bing/wallpapers", get(wallpapers))
        .route("/api/bing/image/archive", get(archive))
        .route("/api/bing/image/today", get(today))
}

type Source = Option<Extension<Arc<Fixtures>>>;

#[derive(Deserialize)]
struct Market {
    market: Option<String>,
    n: Option<usize>,
}
#[derive(Deserialize)]
struct Days {
    days: Option<usize>,
}

fn date(raw: &str) -> Option<String> {
    let d = Date::parse(raw.trim(), format_description!("[year][month][day]")).ok()?;
    (d.year() > 0).then(|| d.to_string())
}
fn now() -> String {
    OffsetDateTime::now_utc().date().to_string()
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
fn absolute(path: &str) -> Option<String> {
    if path.starts_with('/') && !path.starts_with("//") {
        avatar::allowed(&format!("https://cn.bing.com{path}"), true)
    } else {
        avatar::allowed(path, true)
    }
}
fn link(v: &Value) -> Option<String> {
    absolute(text(v, "copyrightlink"))
}
fn base(v: &Value) -> Option<String> {
    absolute(text(v, "urlbase"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Single,
    List,
    Archive,
    Today,
}
fn entry(v: &Value, today: bool) -> Option<Value> {
    let prefix = base(v)?;
    let date = date(text(v, "startdate")).or_else(|| today.then(now))?;
    let title = [text(v, "title"), text(v, "copyright")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or(if today { "Bing" } else { "" });
    Some(
        json!({"date":date,"title":title,"url":format!("{prefix}_1920x1080.jpg"),
        "url_uhd":format!("{prefix}_UHD.jpg"),"copyright":v["copyright"].as_str(),"copyright_url":link(v)}),
    )
}

fn project(kind: Kind, items: &[Value]) -> (Value, bool) {
    match kind {
        Kind::Single => {
            let Some(v) = items.first().filter(|v| absolute(text(v, "url")).is_some()) else {
                return (
                    json!({"url":"","full_url":"","title":"Bing 壁纸暂不可用","description":"","copyright":"","copyright_link":"","date":now()}),
                    false,
                );
            };
            (
                json!({"url":text(v,"url"),"full_url":absolute(text(v,"url")),"title":text(v,"title"),"description":text(v,"desc"),
                "copyright":text(v,"copyright"),"copyright_link":link(v).unwrap_or_default(),"date":date(text(v,"enddate")).unwrap_or_else(now)}),
                true,
            )
        }
        Kind::List => {
            let images:Vec<_>=items.iter().filter_map(|v|{
                let url=text(v,"url");
                let full=absolute(url)?;
                let prefix=base(v);
                Some(json!({"url":url,"full_url":full,"urlbase":if prefix.is_some(){text(v,"urlbase")}else{""},
                    "uhd_url":prefix.map(|p|format!("{p}_UHD.jpg")).unwrap_or_default(),"title":text(v,"title"),"copyright":text(v,"copyright"),
                    "copyright_link":link(v).unwrap_or_default(),"startdate":text(v,"startdate"),"enddate":text(v,"enddate")}))
            }).collect();
            (json!({"images":images}), !images.is_empty())
        }
        Kind::Archive => {
            let mut seen = HashSet::new();
            let rows: Vec<_> = items
                .iter()
                .filter_map(|v| {
                    let item = entry(v, false)?;
                    seen.insert(text(v, "urlbase")).then_some(item)
                })
                .collect();
            (
                json!({"success":true,"data":rows,"count":rows.len()}),
                !rows.is_empty(),
            )
        }
        Kind::Today => {
            if let Some(v) = items.first().and_then(|v| entry(v, true)) {
                (json!({"success":true,"data":v}), true)
            } else {
                (
                    json!({"success":true,"fallback":true,"data":{"date":now(),"title":"Bing 图片暂不可用",
                    "url":"/og-default.png","url_uhd":null,"copyright":null,"copyright_url":null}}),
                    false,
                )
            }
        }
    }
}

async fn read(source: Source, kind: Kind, market: Option<String>, n: usize) -> Result<Json<Value>> {
    let market = market.as_deref().unwrap_or("zh-CN");
    if market.len() > 32 || !(1..=if kind == Kind::Archive { 14 } else { 8 }).contains(&n) {
        return Err(Failure::Invalid);
    }
    let Some(Extension(f)) = source else {
        return Ok(Json(project(kind, &[]).0));
    };
    let key = format!("{kind:?}/{n}/{market}");
    if let Some(value) = f.positive.get(&key).await {
        return Ok(Json(value));
    }
    if let Some(value) = f.empty.get(&key).await {
        return Ok(Json(value));
    }
    let all = f.markets.get(market).map_or(&[][..], Vec::as_slice);
    let (value, found) = project(kind, &all[..n.min(8).min(all.len())]);
    if found && kind != Kind::Today {
        f.positive.insert(key, value.clone()).await;
    } else if !found && kind == Kind::List {
        f.empty.insert(key, value.clone()).await;
    }
    Ok(Json(value))
}
async fn wallpaper(source: Source, Query(q): Query<Market>) -> Result<Json<Value>> {
    read(source, Kind::Single, q.market, 1).await
}
async fn wallpapers(source: Source, Query(q): Query<Market>) -> Result<Json<Value>> {
    read(source, Kind::List, q.market, q.n.unwrap_or(8)).await
}
async fn archive(source: Source, Query(q): Query<Days>) -> Result<Json<Value>> {
    archive_days(source, q.days.unwrap_or(7)).await
}
pub(super) async fn archive_days(source: Source, days: usize) -> Result<Json<Value>> {
    read(source, Kind::Archive, None, days).await
}
async fn today(source: Source) -> Result<Json<Value>> {
    read(source, Kind::Today, None, 1).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn caches_separate_empty_lists_and_never_cache_empty_archives() {
        let f = Arc::new(Fixtures::default());
        let source = Some(Extension(f.clone()));
        let _ = read(source.clone(), Kind::Archive, None, 7).await.unwrap();
        let _ = read(source, Kind::List, None, 7).await.unwrap();
        assert!(f.positive.get("Archive/7/zh-CN").await.is_none());
        assert!(f.empty.get("Archive/7/zh-CN").await.is_none());
        assert!(f.empty.get("List/7/zh-CN").await.is_some());
    }
}
