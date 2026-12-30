//! Batch projection of a startup-supplied, newest-first market response.
use super::*;

#[derive(Deserialize)]
pub(crate) struct Batch {
    idx: Option<i64>,
    n: Option<i64>,
    mkt: Option<String>,
}

type Images = Arc<Vec<Value>>;

pub(super) struct Responses {
    fresh: Cache<(String, usize, usize), Images>,
    last: Cache<String, Images>,
}

impl Default for Responses {
    fn default() -> Self {
        Self {
            fresh: Cache::builder()
                .max_capacity(128)
                .time_to_live(Duration::from_secs(12 * 3600))
                .build(),
            last: Cache::builder()
                .max_capacity(32)
                .time_to_live(Duration::from_secs(24 * 3600))
                .build(),
        }
    }
}

fn safe_path<'a>(row: &'a Value, name: &str) -> &'a str {
    let path = text(row, name);
    if absolute(path).is_some() { path } else { "" }
}

fn image(row: &Value) -> Option<Value> {
    let url = safe_path(row, "url");
    let base = safe_path(row, "urlbase");
    let path = if !url.is_empty() {
        url.to_owned()
    } else if !base.is_empty() {
        format!("{base}_1920x1080.jpg")
    } else {
        return None;
    };
    let full = if path.starts_with('/') {
        format!("https://www.bing.com{path}")
    } else {
        path
    };
    Some(json!({
        "url":url, "urlbase":base, "full_url":avatar::allowed(&full,true)?,
        "title":text(row,"title"), "copyright":text(row,"copyright"),
        "copyrightlink":safe_path(row,"copyrightlink"),
        "startdate":text(row,"startdate"), "enddate":text(row,"enddate")
    }))
}

fn respond(images: &[Value], cache: &'static str) -> Response {
    (
        [
            ("access-control-allow-origin", "*"),
            ("x-bing-cache", cache),
            ("x-rosetta-source", "synthetic"),
        ],
        Json(json!({"images":images})),
    )
        .into_response()
}

pub(crate) async fn wallpapers(source: Source, Query(q): Query<Batch>) -> Result<Response> {
    let Some(Extension(f)) = source else {
        // Retain v50's offline response when the integration is absent.
        return Ok(Json(json!({"images":[]})).into_response());
    };
    let idx = q.idx.unwrap_or(0).clamp(0, 7) as usize;
    let n = q.n.unwrap_or(1).clamp(1, 15) as usize;
    let market = q.mkt.unwrap_or_else(|| "zh-CN".into());
    if market.len() > 32 {
        return Err(Failure::Invalid);
    }
    let key = (market.clone(), idx, n);
    if let Some(rows) = f.batch.fresh.get(&key).await {
        return Ok(respond(&rows, "HIT"));
    }
    let rows: Vec<_> = f
        .markets
        .get(&market)
        .into_iter()
        .flatten()
        .skip(idx)
        .take(n)
        .filter_map(image)
        .collect();
    if !rows.is_empty() {
        let rows = Arc::new(rows);
        f.batch.last.insert(market, rows.clone()).await;
        f.batch.fresh.insert(key, rows.clone()).await;
        return Ok(respond(&rows, "MISS"));
    }
    // Missing or unusable fixture window represents an upstream failure.
    // Never renew the fallback TTL or leak another market's results.
    if let Some(rows) = f.batch.last.get(&market).await {
        return Ok(respond(&rows[..n.min(rows.len())], "FALLBACK"));
    }
    Ok(respond(
        &[
            json!({"url":"","urlbase":"","full_url":"","title":"Bing 壁纸暂不可用",
        "copyright":"Rosetta 内置占位","copyrightlink":"","startdate":"","enddate":""}),
        ],
        "FALLBACK",
    ))
}
