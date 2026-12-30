//! The same limits apply to submitted values and to untrusted stored rows.
use super::*;
use std::sync::LazyLock;

pub(super) const FEATURES: &[&str] = &[
    "enable_comments",
    "enable_registration",
    "enable_rss_feed",
    "enable_search",
    "enable_sitemap",
    "enable_guestbook",
    "enable_dark_mode",
    "enable_like_button",
    "enable_share_buttons",
];

pub(super) fn flag(field: &str) -> bool {
    FEATURES.contains(&field) || matches!(field, "enable_bing_wallpaper" | "maintenance_mode")
}

pub(super) const SOCIAL: &[&str] = &[
    "github_url",
    "x_url",
    "bilibili_url",
    "weibo_url",
    "zhihu_url",
    "youtube_url",
    "linkedin_url",
    "telegram_url",
];

pub(super) fn valid(field: &str, value: &str) -> bool {
    let limit = match field {
        key if flag(key) => {
            return value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false");
        }
        "site_name" | "site_author" => 100,
        "site_subtitle" | "footer_slogan" | "copyright_text" => 200,
        "icp_number" | "police_icp_number" => 50,
        "site_description" | "site_keywords" | "footer_text" => 500,
        "theme_primary" | "theme_accent" => {
            return value.len() == 7
                && value.starts_with('#')
                && value[1..].bytes().all(|c| c.is_ascii_hexdigit());
        }
        "site_logo" | "site_favicon" | "site_icon" | "default_og_image" => {
            return value.is_empty() || public_url(value, true);
        }
        "site_url" => return value.is_empty() || public_url(value, false),
        key if SOCIAL.contains(&key) => return value.is_empty() || public_url(value, false),
        _ => return false,
    };
    value.chars().count() <= limit
        && !value.contains(['<', '>', '@', '\\', '[', ']'])
        && !value.chars().any(char::is_control)
        && !PRIVATE.is_match(value)
}

// These fields are plain labels, never free-form URLs, credentials or HTML.
static PRIVATE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"(?ix)://|%[0-9a-f]{2}|\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b|::|",
        r"\b(?:localhost|[\w.-]+\.(?:internal|local|lan|localhost|intranet|corp|home|private))\b|",
        r"(?:token|password|passwd|secret|api[_-]?key|session|cookie|authorization)\s*[:=]|",
        r"\bbearer\s+|\beyJ[\w-]+\.[\w-]+\.|[a-z0-9_-]{40,}"
    ))
    .expect("constant private metadata pattern")
});

fn public_url(value: &str, image: bool) -> bool {
    if value.chars().count() > 500
        || value.contains(['@', '\\', '?', '#', '%', '<', '>', '"', '\''])
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
        || PRIVATE.is_match(value.split_once("://").map_or(value, |(_, rest)| rest))
    {
        return false;
    }
    if value.starts_with('/') {
        return image && !value.starts_with("//");
    }
    if !value
        .split_once("://")
        .is_some_and(|(_, rest)| !rest.starts_with('/'))
    {
        return false;
    }
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    let Some(url::Host::Domain(domain)) = url.host() else {
        return false;
    };
    let domain = domain.trim_end_matches('.');
    matches!(url.scheme(), "http" | "https")
        && domain.contains('.')
        && !PRIVATE.is_match(domain)
        && domain.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
