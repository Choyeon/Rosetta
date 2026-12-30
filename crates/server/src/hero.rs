//! Hero URLs are inert metadata. No fetch, upload or embed is performed here.
use super::announcements::{Issue, Managed, Outcome, management, now, plain};
use super::*;
use rosetta_database::{
    announcements::{Audience, Entry},
    hero::Hero,
};

pub(super) fn api() -> Router<App> {
    management::<Hero>(
        "/api/admin/hero/slides",
        "/api/admin/hero/slides/{slide_id}",
        "/api/admin/hero/slides/{slide_id}/toggle",
    )
    .route("/api/hero/slides", get(active))
}

pub(super) fn routes(l: Lang) -> Router<App> {
    announcements::panel::<Hero>(l)
}

async fn active(State(s): State<App>) -> Result<Json<Vec<Entry<Hero>>>> {
    let instant = now()?;
    let mut rows = s.db.entries::<Hero>(Audience::Public(&instant)).await?;
    if rows.is_empty() {
        for (index, post) in s.db.hot_posts(5, 30).await?.posts.into_iter().enumerate() {
            let mut slide = Entry::<Hero>::new(&instant);
            slide.id = -(index as i64 + 1);
            slide.sort_order = index as i64;
            let excerpt = post.excerpt.trim();
            slide.fields = Hero {
                title: Some(if post.title.is_empty() {
                    post.slug.clone()
                } else {
                    post.title
                }),
                subtitle: (!excerpt.is_empty()).then(|| excerpt.chars().take(140).collect()),
                cta_url: Some(rosetta_web::article_path(&post.slug)),
                media_url: "/og-default.png".into(),
                overlay_opacity: 45,
                text_align: "left".into(),
                ..Hero::default()
            };
            rows.push(slide);
        }
    }
    Ok(Json(rows))
}

fn local(value: &str) -> bool {
    value.starts_with('/') && !value.starts_with("//")
}

fn web_url(value: &str) -> Option<Url> {
    Url::parse(value).ok().filter(|url| {
        matches!(url.scheme(), "https" | "http")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn youtube(value: &str) -> bool {
    fn valid_id(id: &str) -> bool {
        id.len() == 11
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }
    if valid_id(value) {
        return true;
    }
    let Some(url) = web_url(value) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default();
    let mut parts = url.path().trim_start_matches('/').split('/');
    match host.strip_prefix("www.").unwrap_or(host) {
        "youtu.be" => parts.next().is_some_and(valid_id),
        "youtube.com" | "m.youtube.com" | "youtube-nocookie.com" => {
            if url.path().trim_end_matches('/') == "/watch" {
                return url
                    .query_pairs()
                    .find(|(k, _)| k == "v")
                    .is_some_and(|(_, id)| valid_id(&id));
            }
            matches!(parts.next(), Some("shorts" | "embed" | "live" | "v"))
                && parts.next().is_some_and(valid_id)
        }
        _ => false,
    }
}

fn address(field: &str, value: &str) -> Outcome<()> {
    plain(field, value, 500)?;
    if value.contains('\\') || value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Issue::field(field));
    }
    Ok(())
}

fn copy(field: &str, text: &str) -> Outcome<()> {
    plain(field, text, 8000)?;
    if text.trim_start().starts_with('{') {
        let labels: std::collections::BTreeMap<String, String> =
            serde_json::from_str(text).map_err(|_| Issue::field(field))?;
        for (locale, label) in labels {
            if !matches!(locale.as_str(), "zh" | "en" | "ja" | "zh_Hant")
                || label.contains(['<', '>', '\0'])
            {
                return Err(Issue::field(field));
            }
        }
    }
    Ok(())
}

impl Managed for Hero {
    const PARAM: &'static str = "path.slide_id";
    const MISSING: &'static str = "Hero 幻灯片不存在";
    const DELETED: &'static str = "Hero 幻灯片已删除";
    fn validate(&self, creating: bool) -> Outcome<()> {
        let url = &self.media_url;
        address("media_url", url)?;
        let valid = match self.media_type.as_str() {
            "image" => local(url) || web_url(url).is_some(),
            "video" => local(url),
            "youtube" => youtube(url),
            _ => return Err(Issue::field("media_type")),
        };
        if !valid {
            return Err(if creating {
                Issue::field("media_url")
            } else {
                Issue::Invalid("媒体类型与地址不匹配")
            });
        }
        for (key, value) in [
            ("poster_url", &self.poster_url),
            ("cta_url", &self.cta_url),
            ("cta_secondary_url", &self.cta_secondary_url),
        ] {
            if let Some(link) = value {
                address(key, link)?;
                let anchor = key != "poster_url" && link.starts_with('#');
                if !anchor && !local(link) && web_url(link).is_none() {
                    return Err(Issue::field(key));
                }
            }
        }
        for (key, value) in [
            ("title", &self.title),
            ("subtitle", &self.subtitle),
            ("cta_text", &self.cta_text),
            ("cta_secondary_text", &self.cta_secondary_text),
        ] {
            if let Some(text) = value {
                copy(key, text)?;
            }
        }
        if !(0..=100).contains(&self.overlay_opacity) {
            return Err(Issue::field("overlay_opacity"));
        }
        if !self
            .overlay_color
            .strip_prefix('#')
            .is_some_and(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Issue::field("overlay_color"));
        }
        if !matches!(self.text_align.as_str(), "left" | "center" | "right") {
            return Err(Issue::field("text_align"));
        }
        if !matches!(self.text_color.as_str(), "light" | "dark") {
            return Err(Issue::field("text_color"));
        }
        Ok(())
    }
}
