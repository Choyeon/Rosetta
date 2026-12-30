//! Upload is a private preview. Publishing still goes through the versioned
//! profile writer, just like the legacy upload-then-save client.
use super::*;
use axum::{
    extract::{FromRequest, Multipart, multipart::MultipartError},
    routing::{MethodRouter, put},
};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, codecs::jpeg::JpegEncoder,
};
use std::io::Cursor;

const MAX_FILE: usize = 10 * 1024 * 1024;
const MAX_BODY: usize = MAX_FILE + 16 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 12_000_000;

pub(super) fn api() -> Router<App> {
    let mut api = Router::new();
    for (kind, name) in [(Avatar, "avatar"), (Cover, "cover")] {
        let media = Router::new()
            .route(&format!("/api/media/{name}"), upload_route())
            .route(
                &format!("/api/v1/media/{name}"),
                upload_route().delete(discard),
            )
            .route(&format!("/media/{name}s/{{filename}}"), get(image))
            .route(&format!("/api/media/{name}s/{{filename}}"), get(image))
            .route(&format!("/api/v1/media/{name}s/{{filename}}"), get(image))
            .layer(Extension(kind));
        api = api.merge(media);
    }
    api.route("/api/users/me/avatar", put(profiles::update_avatar))
        .route("/api/v1/users/me/avatar", put(profiles::update_avatar))
        .route("/api/users/me/cover", put(profiles::update_cover))
        .route("/api/v1/users/me/cover", put(profiles::update_cover))
}

pub(super) fn routes(l: Lang) -> Router<App> {
    let mut routes = Router::new();
    for (kind, name) in [(Avatar, "avatar"), (Cover, "cover")] {
        routes = routes.merge(
            Router::new()
                .route(&l.path(&format!("/account/{name}")), upload_route())
                .route(
                    &l.path(&format!("/account/{name}/discard")),
                    post(discard_form),
                )
                .layer(Extension(kind)),
        );
    }
    routes
}

fn upload_route() -> MethodRouter<App> {
    post(upload).layer(DefaultBodyLimit::max(MAX_BODY))
}

struct Photo {
    jpeg: Vec<u8>,
    width: u32,
    height: u32,
}

fn file_format(kind: ProfileImage, name: &str, mime: &str) -> Result<ImageFormat> {
    if name.contains(['/', '\\']) || name.chars().any(char::is_control) {
        return Err(Failure::ImageType(kind));
    }
    let (stem, ext) = name.rsplit_once('.').ok_or(Failure::ImageType(kind))?;
    if stem.trim().is_empty() {
        return Err(Failure::ImageType(kind));
    }
    let format = match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        "webp" => ImageFormat::WebP,
        "gif" => ImageFormat::Gif,
        _ => return Err(Failure::ImageType(kind)),
    };
    if !mime.eq_ignore_ascii_case(format.to_mime_type()) {
        return Err(Failure::ImageType(kind));
    }
    Ok(format)
}

fn normalize(kind: ProfileImage, bytes: &[u8], format: ImageFormat) -> Result<Photo> {
    if image::guess_format(bytes).ok() != Some(format) {
        return Err(Failure::ImageType(kind));
    }
    // A first-frame decoder can succeed even when the container was cut short.
    let complete = match format {
        ImageFormat::Png => bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82"),
        ImageFormat::Jpeg => bytes.ends_with(&[0xff, 0xd9]),
        ImageFormat::Gif => bytes.ends_with(b";"),
        ImageFormat::WebP => bytes.get(4..8) == Some(&((bytes.len() - 8) as u32).to_le_bytes()[..]),
        _ => false,
    };
    if !complete {
        return Err(Failure::ImageInvalid(kind));
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let bad = |_| Failure::ImageInvalid(kind);
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    if !(1..=MAX_PIXELS).contains(&pixels) || decoder.total_bytes() > 64 * 1024 * 1024 {
        return Err(Failure::ImageInvalid(kind));
    }
    let orientation = decoder.orientation().map_err(bad)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(bad)?;
    img.apply_orientation(orientation);
    // Orientation may swap the axes. Keep the whole frame for responsive
    // banners and let CSS crop it to the available viewport.
    let (max_width, max_height, max_bytes) = match kind {
        Avatar => (512, 512, 1024 * 1024),
        Cover => (1600, 900, 3 * 1024 * 1024),
    };
    if img.width() > max_width || img.height() > max_height {
        img = img.resize(max_width, max_height, image::imageops::FilterType::Triangle);
    }
    // Composite transparency onto white rather than revealing hidden RGB data.
    let rgb = if img.color().has_alpha() {
        let mut rgb = image::RgbImage::new(img.width(), img.height());
        for (dst, src) in rgb.pixels_mut().zip(img.to_rgba8().pixels()) {
            let alpha = u16::from(src[3]);
            for (c, &value) in dst.0.iter_mut().zip(&src.0) {
                *c = (255 - ((255 - u16::from(value)) * alpha + 127) / 255) as u8;
            }
        }
        rgb
    } else {
        img.into_rgb8()
    };
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&rgb)
        .map_err(bad)?;
    if jpeg.len() > max_bytes {
        return Err(Failure::ImageInvalid(kind));
    }
    Ok(Photo {
        jpeg,
        width: rgb.width(),
        height: rgb.height(),
    })
}

fn part_error(kind: ProfileImage, error: MultipartError) -> Failure {
    if error.status() == Status::PAYLOAD_TOO_LARGE {
        Failure::ImageSize(kind)
    } else {
        Failure::Invalid
    }
}

async fn read_file(kind: ProfileImage, s: &App, req: Request) -> Result<(Vec<u8>, ImageFormat)> {
    if req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|n| n > MAX_BODY as u64)
    {
        return Err(Failure::ImageSize(kind));
    }
    let mut parts = Multipart::from_request(req, s)
        .await
        .map_err(|_| Failure::Invalid)?;
    let mut file = parts
        .next_field()
        .await
        .map_err(|e| part_error(kind, e))?
        .ok_or(Failure::Invalid)?;
    if file.name() != Some("file") {
        return Err(Failure::Invalid);
    }
    let format = file_format(
        kind,
        file.file_name().unwrap_or_default(),
        file.content_type().unwrap_or_default(),
    )?;
    let mut data = Vec::new();
    while let Some(chunk) = file.chunk().await.map_err(|e| part_error(kind, e))? {
        if chunk.len() > MAX_FILE - data.len() {
            return Err(Failure::ImageSize(kind));
        }
        data.extend_from_slice(&chunk);
    }
    drop(file);
    if parts
        .next_field()
        .await
        .map_err(|e| part_error(kind, e))?
        .is_some()
    {
        return Err(Failure::Invalid);
    }
    Ok((data, format))
}

#[derive(Serialize)]
struct Uploaded {
    url: String,
    filename: String,
    width: u32,
    height: u32,
}

async fn stage(kind: ProfileImage, s: &App, headers: &HeaderMap, req: Request) -> Result<Uploaded> {
    let user = s.current(headers).await?;
    let permit = s
        .image_jobs
        .clone()
        .try_acquire_owned()
        .map_err(|_| Failure::Busy)?;
    let (data, format) = tokio::time::timeout(Duration::from_secs(60), read_file(kind, s, req))
        .await
        .map_err(|_| Failure::Invalid)??;
    let photo = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        normalize(kind, &data, format)
    })
    .await
    .map_err(|_| Failure::Internal)??;
    let _guard = s.writes.lock().await;
    let current = s.current(headers).await?;
    let url = kind.path(rand::random());
    if current.id != user.id
        || current.session_version != user.session_version
        || !s.db.stage_image(kind, &current, &url, &photo.jpeg).await?
    {
        return Err(Failure::Unauthorized);
    }
    let filename = url
        .strip_prefix(kind.directory())
        .ok_or(Failure::Internal)?
        .to_owned();
    Ok(Uploaded {
        url,
        filename,
        width: photo.width,
        height: photo.height,
    })
}

async fn upload(
    Extension(kind): Extension<ProfileImage>,
    State(s): State<App>,
    headers: HeaderMap,
    req: Request,
) -> Result<Response> {
    let native = req.extensions().get::<Lang>().copied();
    let legacy = req.uri().path().starts_with("/api/media/");
    let result = stage(kind, &s, &headers, req).await;
    if let Some(l) = native {
        let actor = s.current(&headers).await?;
        let mut profile = s.user_details(actor.id).await?;
        let prefs = s.db.preferences(actor.id).await?;
        let mut images = s.db.saved_images(actor.id).await?;
        let (status, notice) = match result {
            Ok(upload) => {
                match kind {
                    Avatar => {
                        images.avatar = Some(upload.url.clone());
                        profile.avatar = Some(upload.url);
                        profile.avatar_source = "custom".into();
                    }
                    Cover => {
                        images.cover = Some(upload.url.clone());
                        profile.cover_image = Some(upload.url);
                    }
                }
                (Status::OK, SettingsNotice::Preview(kind))
            }
            Err(e) => (e.details().0, SettingsNotice::Error(e.message(l))),
        };
        return Ok((
            status,
            Html(s.page(l).settings(&profile, &prefs, &images, Some(notice))),
        )
            .into_response());
    }
    let upload = result?;
    Ok(if legacy {
        Json(upload).into_response()
    } else {
        ok(upload).into_response()
    })
}

async fn image(
    State(s): State<App>,
    headers: HeaderMap,
    Extension(kind): Extension<ProfileImage>,
    Path(filename): Path<String>,
) -> Result<Response> {
    let viewer = match s.current(&headers).await {
        Ok(user) => Some(user),
        Err(Failure::Unauthorized) => None,
        Err(e) => return Err(e),
    };
    let path = format!("{}{filename}", kind.directory());
    let jpeg =
        s.db.profile_image(kind, &path, viewer.as_ref())
            .await?
            .ok_or(Failure::Missing)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "no-store, private"),
            (header::VARY, "Cookie"),
            (
                axum::http::HeaderName::from_static("cross-origin-resource-policy"),
                "same-origin",
            ),
        ],
        jpeg,
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    url: String,
}

async fn remove_preview(
    kind: ProfileImage,
    s: &Service,
    headers: &HeaderMap,
    preview: Preview,
) -> Result<()> {
    let _guard = s.writes.lock().await;
    let user = s.current(headers).await?;
    if !s.db.discard_image(kind, user.id, &preview.url).await? {
        return Err(Failure::Missing);
    }
    Ok(())
}

async fn discard(
    State(s): State<App>,
    headers: HeaderMap,
    Extension(kind): Extension<ProfileImage>,
    Json(preview): Json<Preview>,
) -> Result<Response> {
    remove_preview(kind, &s, &headers, preview).await?;
    Ok(ok(json!({"discarded":true})).into_response())
}

async fn discard_form(
    Extension(kind): Extension<ProfileImage>,
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Form(preview): Form<Preview>,
) -> Result<Response> {
    match remove_preview(kind, &s, &headers, preview).await {
        Ok(()) | Err(Failure::Missing) => Ok(redirect(l, "/account/settings")),
        Err(e) => Err(e),
    }
}
