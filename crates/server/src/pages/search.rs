use super::*;
use rosetta_database::search_placeholders::{LANGS, Placeholder, localized};
use rosetta_web::pages::Search;

#[derive(Default, Deserialize)]
pub(super) struct Filters {
    q: Option<String>,
    category: Option<String>,
    tag: Option<String>,
    page: Option<u32>,
    batch: Option<u32>,
}

// The migrated public list only supplies titles and excerpts. Never read draft
// or full article bodies, or scan an unbounded collection for one request.
const WINDOW: i64 = 200;

pub(super) async fn show(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Query(q): Query<Filters>,
) -> Result<Response> {
    let config = s.seo_config.read(&s.db).await?;
    if settings::Group::Features.view(&config.site)["enable_search"] != true {
        return Ok(Html(s.page(l).search(None)).into_response());
    }
    let keyword = q.q.as_deref().unwrap_or_default().trim();
    let page = q.page.unwrap_or(1);
    let batch = q.batch.unwrap_or(1);
    if keyword.chars().count() > 120
        || keyword.chars().any(char::is_control)
        || batch == 0
        || !(1..=10).contains(&page)
    {
        return Ok(public::not_found(&s, l));
    }
    let (Ok(category), Ok(tag)) = (
        articles::filter_slug(q.category),
        articles::filter_slug(q.tag),
    ) else {
        return Ok(public::not_found(&s, l));
    };
    let active = !keyword.is_empty() || category.is_some() || tag.is_some();
    let mut items = if active {
        s.db.filtered_posts(
            category.as_deref(),
            tag.as_deref(),
            WINDOW + 1,
            i64::from(batch - 1) * WINDOW,
        )
        .await?
    } else {
        Vec::new()
    };
    if batch > 1 && items.is_empty() {
        return Ok(public::not_found(&s, l));
    }
    let older = items.len() > WINDOW as usize;
    items.truncate(WINDOW as usize);
    let scanned = items.len();
    if !keyword.is_empty() {
        let needle = keyword.to_lowercase();
        items.retain(|p| {
            p.title.to_lowercase().contains(&needle) || p.body.to_lowercase().contains(&needle)
        });
    }
    let total = items.len();
    let start = (page - 1) as usize * articles::PAGE_SIZE as usize;
    if page > 1 && start >= total {
        return Ok(public::not_found(&s, l));
    }
    let end = (start + articles::PAGE_SIZE as usize).min(total);
    let path = |batch: u32, page: u32| {
        let mut url = url::form_urlencoded::Serializer::new(String::new());
        if !keyword.is_empty() {
            url.append_pair("q", keyword);
        }
        if let Some(slug) = &category {
            url.append_pair("category", slug);
        }
        if let Some(slug) = &tag {
            url.append_pair("tag", slug);
        }
        if batch > 1 {
            url.append_pair("batch", &batch.to_string());
        }
        if page > 1 {
            url.append_pair("page", &page.to_string());
        }
        let query = url.finish();
        if query.is_empty() {
            "/search".to_owned()
        } else {
            format!("/search?{query}")
        }
    };
    let hints = s.db.site_list::<Placeholder>().await?;
    let hint = hints
        .iter()
        .filter(|r| r.is_active)
        .map(|r| localized(&r.data.text, LANGS[l as usize]))
        .find(|s| !s.is_empty());
    let input = Search {
        keyword,
        category: category.as_deref(),
        tag: tag.as_deref(),
        active,
        hint,
        categories: s.db.terms(Kind::Category).await?,
        tags: s.db.terms(Kind::Tag).await?,
        posts: &items[start..end],
        total,
        scanned,
        current: path(batch, page),
        previous: (page > 1).then(|| path(batch, page - 1)),
        next: (end < total).then(|| path(batch, page + 1)),
        newer: (batch > 1).then(|| path(batch - 1, 1)),
        older: older.then(|| path(batch + 1, 1)),
    };
    Ok(Html(s.page(l).search(Some(input))).into_response())
}
