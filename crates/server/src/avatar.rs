//! Shared offline image lookup. Never redirect a browser to an external URL.
use super::*;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD},
};
use image::{ImageFormat, ImageReader, Limits};
use std::io::Cursor;

const AVATAR: &[&str] = &[
    "gravatar.com",
    "gravatar.cn",
    "wp.com",
    "githubusercontent.com",
    "dicebear.com",
    "dicebear.me",
    "cravatar.cn",
    "cravatar.com",
    "gravatar.cat.net",
    "gravatar.loli.net",
    "geekzu.org",
    "v2ex.com",
    "i.pfx.cc",
    "qlogo.cn",
    "qpic.cn",
];
const BING: &[&str] = &["bing.com", "bing.net", "windows.net", "microsoft.com"];

pub(super) fn allowed(raw: &str, bing: bool) -> Option<String> {
    if raw.len() > 4096 || raw.contains('\\') || raw.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "https" | "http")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let domain = url.domain()?;
    let list = if bing { BING } else { AVATAR };
    list.iter()
        .any(|suffix| {
            domain == *suffix
                || domain
                    .strip_suffix(suffix)
                    .is_some_and(|s| s.ends_with('.'))
        })
        .then(|| url.into())
}

#[derive(Clone)]
pub(super) struct Image {
    mime: &'static str,
    bytes: Bytes,
}
impl Image {
    /// Run once at startup. Refuse mislabeled, malformed, oversized or active content.
    pub(super) fn checked(mime: &str, bytes: Bytes) -> Option<Self> {
        if bytes.len() > 10 * 1024 * 1024 {
            return None;
        }
        let format = image::guess_format(&bytes).ok()?;
        if !matches!(
            format,
            ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP | ImageFormat::Gif
        ) || !mime
            .split(';')
            .next()?
            .trim()
            .eq_ignore_ascii_case(format.to_mime_type())
        {
            return None;
        }
        let mut reader = ImageReader::with_format(Cursor::new(bytes.as_ref()), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        reader.decode().ok()?;
        Some(Self {
            mime: format.to_mime_type(),
            bytes,
        })
    }
}

#[derive(Deserialize)]
pub(super) struct Source {
    src: String,
    fallback: Option<String>,
}

pub(super) async fn avatar(
    Query(q): Query<Source>,
    data: Option<Extension<Arc<bing::Fixtures>>>,
) -> Result<Response> {
    if !matches!(
        q.fallback.as_deref(),
        None | Some("0" | "1" | "true" | "false")
    ) {
        return Err(Failure::Invalid);
    }
    Ok(serve(q.src, false, data).await)
}
pub(super) async fn image(
    Query(q): Query<Source>,
    data: Option<Extension<Arc<bing::Fixtures>>>,
) -> Response {
    serve(q.src, true, data).await
}

async fn serve(src: String, bing: bool, data: Option<Extension<Arc<bing::Fixtures>>>) -> Response {
    let fallback = || Redirect::temporary("/og-default.png").into_response();
    let Some(Extension(data)) = data else {
        return fallback();
    };
    if src.len() > 5500 {
        return fallback();
    }
    let encoded = src.trim_end_matches('=');
    let bytes = if bing {
        STANDARD_NO_PAD.decode(encoded.replace(' ', "+"))
    } else {
        URL_SAFE_NO_PAD.decode(encoded)
    };
    let Some(key) = bytes
        .ok()
        .and_then(|v| String::from_utf8(v).ok())
        .and_then(|v| allowed(&v, bing))
    else {
        return fallback();
    };
    let Some(image) = data.image(&key).await else {
        return fallback();
    };
    let cache = if bing {
        "public, max-age=2592000, immutable"
    } else {
        "public, max-age=604800, immutable"
    };
    (
        [
            (header::CONTENT_TYPE, image.mime),
            (header::CACHE_CONTROL, cache),
        ],
        image.bytes,
    )
        .into_response()
}
