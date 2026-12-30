use super::*;
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use rosetta_web::pages::Wallpaper;

pub(super) async fn enabled(s: &App) -> Result<bool> {
    let Json(config) = settings::public(State(s.clone())).await?;
    Ok(config["enable_bing_wallpaper"] != false)
}

fn proxy(url: &str) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("src", &STANDARD_NO_PAD.encode(url))
        .finish();
    format!("/api/bing/image?{query}")
}

pub(super) async fn show(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    source: Option<Extension<Arc<bing::Fixtures>>>,
) -> Result<Html<String>> {
    if !enabled(&s).await? {
        return Ok(Html(s.page(l).wallpapers(None)));
    }
    let Json(archive) = bing::archive_days(source.clone(), 8).await?;
    let mut cards = Vec::new();
    if let (Some(rows), Some(Extension(fixtures))) = (archive["data"].as_array(), source) {
        for row in rows {
            let Some(url) = row["url"]
                .as_str()
                .and_then(|url| avatar::allowed(url, true))
            else {
                continue;
            };
            // The proxy falls back to a local placeholder. Never offer
            // that placeholder as a downloadable photo.
            let available = fixtures.image(&url).await.is_some();
            cards.push(Wallpaper {
                date: row["date"].as_str().unwrap_or_default(),
                title: row["title"].as_str().unwrap_or_default(),
                credit: row["copyright"].as_str().unwrap_or_default(),
                image: proxy(&url),
                available,
            });
        }
    }
    Ok(Html(s.page(l).wallpapers(Some(&cards))))
}
