//! These routes always describe the visitor view, even for a signed-in owner.

use super::*;
use regex::Regex;
use rosetta_database::{AuthorKey, SeoArticle};
use rosetta_web::{article_path, author_path};
use serde_json::Value;
use std::sync::LazyLock;

fn description(excerpt: &str) -> Result<String> {
    // Stored excerpts can end halfway through a shortcode or HTML element.
    static MARKUP: LazyLock<std::result::Result<Regex, regex::Error>> =
        LazyLock::new(|| Regex::new(r"\[/?[A-Za-z_][^\[\]]*(?:\]|$)|<[^>]*(?:>|$)"));
    let markup = MARKUP.as_ref().map_err(|_| Failure::Internal)?;
    Ok(markup
        .replace_all(excerpt, " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" "))
}

enum Format {
    OpenGraph,
    Schema,
}

async fn article(s: &Service, site: &str, post: SeoArticle, format: Format) -> Result<Value> {
    let base = &s.base;
    let url = format!("{base}{}", article_path(&post.slug));
    let settings = s.seo_config.read(&s.db).await?;
    let image = settings.image(base);
    let description = description(&post.excerpt)?;
    let published = feeds::seo_date(&post.published);
    let modified = feeds::seo_date(&post.modified);
    let author = post
        .author_id
        .zip(post.username.as_deref())
        .map(|(id, name)| format!("{base}{}", author_path(id, name)));
    match format {
        Format::OpenGraph => {
            let text: String = description.chars().take(200).collect();
            let mut data = json!({
                "og:type":"article","og:title":post.title,"og:description":text,
                "og:image":image,"og:image:alt":post.title,"og:url":url,
                "og:site_name":site,"og:locale":"zh_CN",
                "article:published_time":published,"article:modified_time":modified,
                "article:author":author,"twitter:card":"summary_large_image",
                "twitter:title":post.title,"twitter:description":text,"twitter:image":image
            });
            let handle = settings.setting("twitter_handle");
            if !handle.is_empty() {
                data["twitter:site"] = json!(format!("@{}", handle.trim_start_matches('@')));
            }
            Ok(data)
        }
        Format::Schema => {
            let name = post.nickname.filter(|n| !n.is_empty()).or(post.username);
            let mut data = json!({
                "@context":"https://schema.org","@type":"Article","headline":post.title,
                "description":description,"image":image,"datePublished":published,"dateModified":modified,
                "author":{"@type":"Person","name":name.as_deref().unwrap_or("Anonymous"),"url":author},
                "publisher":{"@type":"Organization","name":site,
                    "logo":{"@type":"ImageObject","url":format!("{base}/assets/rosetta.png")}},
                "mainEntityOfPage":{"@type":"WebPage","@id":url},"url":url
            });
            if let Some(category) = post.category {
                data["articleSection"] = Value::String(category);
            }
            Ok(data)
        }
    }
}

async fn person(s: &Service, id: i64) -> Result<Value> {
    let Some(a) = s.db.author(AuthorKey::Id(id), None).await? else {
        return Ok(json!({"error":"Person not found"}));
    };
    let url = format!("{}{}", s.base, author_path(a.id, &a.username));
    let image = a
        .resolved_avatar_url
        .map(|path| format!("{}{path}", s.base));
    let links: Vec<_> = [a.github, a.website]
        .into_iter()
        .flatten()
        .filter(|v| !v.is_empty())
        .collect();
    Ok(json!({
        "@context":"https://schema.org","@type":"Person",
        "name":a.nickname.filter(|n|!n.is_empty()).unwrap_or(a.username),
        "image":image,"description":a.bio,"url":url,"sameAs":links
    }))
}

async fn metadata(
    s: &Service,
    (kind, raw): (String, String),
    format: Format,
) -> Result<Json<Value>> {
    let id = legacy_read::integer(&raw).ok_or(Failure::Invalid)?;
    let site = s.site.get().ok_or(Failure::SetupRequired)?;
    let data = match (kind.as_str(), format) {
        ("article" | "post", format) => match s.db.seo_article(id).await? {
            Some(post) if articles::valid_slug(&post.slug) => {
                article(s, site, post, format).await?
            }
            _ => json!({"error":"Article not found"}),
        },
        ("person", Format::Schema) => person(s, id).await?,
        // Add SearchAction only when a public search route is available.
        ("website", Format::Schema) => json!({
            "@context":"https://schema.org","@type":"WebSite","name":site,
            "description":s.seo_config.read(&s.db).await?.setting("default_description"),"url":s.base
        }),
        ("breadcrumb", Format::Schema) => json!({
            "@context":"https://schema.org","@type":"BreadcrumbList",
            "itemListElement":[{"@type":"ListItem","position":1,"name":"首页","item":s.base}]
        }),
        _ => json!({"error":"Unsupported resource type"}),
    };
    Ok(Json(data))
}

pub(crate) async fn open_graph(
    State(s): State<App>,
    Path(key): Path<(String, String)>,
) -> Result<Json<Value>> {
    metadata(&s, key, Format::OpenGraph).await
}

pub(crate) async fn schema(
    State(s): State<App>,
    Path(key): Path<(String, String)>,
) -> Result<Json<Value>> {
    metadata(&s, key, Format::Schema).await
}
