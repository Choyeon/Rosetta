//! Media library and public binary reads.
//!
//! Uploaded bytes are stored in the Rust preview database. The public URL is
//! still stable and is served by this module, so callers do not need to know
//! how the preview stores the payload.

use super::*;
use axum::{
    body::Body,
    extract::{Multipart, multipart::MultipartError},
    routing::{delete, get, post},
};
use rosetta_database::{MediaRecord, NewMedia};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::Cursor, path::Path as FsPath, sync::LazyLock};

pub(super) const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAX_LIBRARY_BYTES: usize = 20 * 1024 * 1024;

#[derive(Default, Deserialize)]
struct ListQuery {
    page: Option<i64>,
    page_size: Option<i64>,
    file_type: Option<String>,
    category: Option<String>,
    search: Option<String>,
    sort_by: Option<String>,
    sort_order: Option<String>,
}

#[derive(Deserialize)]
struct UpdateRequest {
    title: Option<String>,
    alt_text: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
struct BatchDeleteRequest {
    ids: Vec<i64>,
}

#[derive(Default)]
struct UploadInput {
    filename: String,
    content: Vec<u8>,
    category: Option<String>,
    title: Option<String>,
    alt_text: Option<String>,
    description: Option<String>,
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/media/library/batch", delete(batch_delete))
        .route("/api/media/library/stats", get(stats))
        .route("/api/media/library", get(list).post(upload_library))
        .route("/api/media/library/upload", post(upload_library))
        .route(
            "/api/media/library/{media_id}",
            get(detail).put(update).delete(delete_by_id),
        )
        .route("/api/media/upload", post(upload_image))
        .route("/api/media/upload/stream", post(upload_image))
        .route("/api/media/bing-wallpaper", get(bing::media_wallpapers))
        .route(
            "/api/media/{category}/{filename}",
            get(read).delete(delete_by_path),
        )
        .route("/media/{category}/{filename}", get(read))
        .layer(DefaultBodyLimit::max(MAX_LIBRARY_BYTES + 64 * 1024))
}

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(
            &l.path("/admin/media/library"),
            get(library_page).post(upload_form),
        )
        .route(&l.path("/admin/media/library/{id}"), post(update_form))
        .route(
            &l.path("/admin/media/library/{id}/delete"),
            post(delete_form),
        )
        .layer(DefaultBodyLimit::max(MAX_LIBRARY_BYTES + 64 * 1024))
}

async fn read_parts(mut parts: Multipart, limit: usize) -> Result<UploadInput> {
    let mut input = UploadInput::default();
    while let Some(mut field) = parts.next_field().await.map_err(part_error)? {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "file" {
            if !input.filename.is_empty() {
                return Err(Failure::Invalid);
            }
            input.filename = field
                .file_name()
                .filter(|s| !s.is_empty())
                .ok_or(Failure::Invalid)?
                .to_owned();
            while let Some(chunk) = field.chunk().await.map_err(part_error)? {
                if input.content.len().saturating_add(chunk.len()) > limit {
                    return Err(Failure::MediaSize);
                }
                input.content.extend_from_slice(&chunk);
            }
        } else {
            let value = field.text().await.map_err(part_error)?;
            match name.as_str() {
                "category" => input.category = Some(value),
                "title" => input.title = Some(value),
                "alt_text" => input.alt_text = Some(value),
                "description" => input.description = Some(value),
                _ => {}
            }
        }
    }
    if input.filename.is_empty() || input.content.is_empty() {
        return Err(Failure::Invalid);
    }
    Ok(input)
}

fn part_error(error: MultipartError) -> Failure {
    if error.status() == Status::PAYLOAD_TOO_LARGE {
        Failure::MediaSize
    } else {
        Failure::Invalid
    }
}

fn clean_filename(value: &str) -> Result<(String, String)> {
    if value.is_empty() || value.chars().any(char::is_control) || value.contains(['/', '\\', ':']) {
        return Err(Failure::MediaType);
    }
    let name = FsPath::new(value)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .ok_or(Failure::MediaType)?;
    let (stem, ext) = name.rsplit_once('.').ok_or(Failure::MediaType)?;
    if stem.trim().is_empty() {
        return Err(Failure::MediaType);
    }
    let ext = ext.to_ascii_lowercase();
    let name = format!("{}.{}", stem.chars().take(220).collect::<String>(), ext);
    Ok((name, ext))
}

fn file_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" => "image",
        "mp4" | "webm" | "mov" => "video",
        "mp3" | "wav" | "ogg" => "audio",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" => "document",
        _ => return None,
    })
}

fn canonical_mime(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "pdf" => "application/pdf",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

// Accept a small, static subset only. No entities, declarations, namespaces
// other than SVG, external resources, CSS, animation or executable attributes.
fn static_svg(content: &[u8]) -> Result<()> {
    static ATTRIBUTE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"^([a-zA-Z-]+)\s*=\s*("[^"]*"|'[^']*')"#).unwrap());
    let text = std::str::from_utf8(content)
        .map_err(|_| Failure::MediaSvgUnsafe)?
        .trim();
    if !text.starts_with("<svg") {
        return Err(Failure::MediaMagicMismatch);
    }
    if text.contains(['&', '\0', '\\']) {
        return Err(Failure::MediaSvgUnsafe);
    }
    let mut stack = Vec::new();
    for (i, part) in text.split('<').skip(1).enumerate() {
        let (tag, tail) = part.split_once('>').ok_or(Failure::MediaSvgUnsafe)?;
        if let Some(close) = tag.strip_prefix('/') {
            if stack.pop() != Some(close.trim_end()) {
                return Err(Failure::MediaSvgUnsafe);
            }
        } else {
            let inner = tag.strip_suffix('/').unwrap_or(tag);
            let (name, mut attrs) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
            if i == 0 {
                if name != "svg" {
                    return Err(Failure::MediaSvgUnsafe);
                }
            } else if stack.is_empty()
                || !matches!(
                    name,
                    "g" | "path"
                        | "rect"
                        | "circle"
                        | "ellipse"
                        | "line"
                        | "polyline"
                        | "polygon"
                        | "text"
                        | "tspan"
                        | "title"
                        | "desc"
                )
            {
                return Err(Failure::MediaSvgUnsafe);
            }
            while !attrs.trim_start().is_empty() {
                attrs = attrs.trim_start();
                let matched = ATTRIBUTE.captures(attrs).ok_or(Failure::MediaSvgUnsafe)?;
                let value = &matched[2][1..matched[2].len() - 1];
                let safe = match &matched[1] {
                    "xmlns" => value == "http://www.w3.org/2000/svg",
                    "viewBox" | "width" | "height" | "x" | "y" | "x1" | "x2" | "y1" | "y2"
                    | "cx" | "cy" | "r" | "rx" | "ry" | "d" | "points" | "fill" | "stroke"
                    | "stroke-width" | "stroke-linecap" | "stroke-linejoin" | "stroke-opacity"
                    | "opacity" | "fill-opacity" | "fill-rule" | "font-size" | "text-anchor" => {
                        value
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b" .,#%+-\t\r\n".contains(&c))
                    }
                    _ => false,
                };
                if !safe {
                    return Err(Failure::MediaSvgUnsafe);
                }
                attrs = &attrs[matched[0].len()..];
                if !attrs.is_empty() && !attrs.starts_with(char::is_whitespace) {
                    return Err(Failure::MediaSvgUnsafe);
                }
            }
            if !tag.ends_with('/') {
                if stack.len() >= 64 {
                    return Err(Failure::MediaSvgUnsafe);
                }
                stack.push(name);
            }
        }
        if stack.is_empty() && !tail.trim().is_empty() {
            return Err(Failure::MediaSvgUnsafe);
        }
    }
    stack
        .is_empty()
        .then_some(())
        .ok_or(Failure::MediaSvgUnsafe)
}

fn validate_content(ext: &str, kind: &str, content: &[u8]) -> Result<(Option<i64>, Option<i64>)> {
    if content.is_empty() {
        return Err(Failure::MediaInvalid);
    }
    if kind == "image" {
        if ext == "svg" {
            static_svg(content)?;
            return Ok((None, None));
        }
        let matches = match ext {
            "jpg" | "jpeg" => content.starts_with(&[0xff, 0xd8, 0xff]),
            "png" => content.starts_with(b"\x89PNG\r\n\x1a\n"),
            "gif" => content.starts_with(b"GIF8"),
            "webp" => content.get(0..4) == Some(b"RIFF") && content.get(8..12) == Some(b"WEBP"),
            _ => false,
        };
        if !matches {
            return Err(Failure::MediaMagicMismatch);
        }
        let complete = match ext {
            "jpg" | "jpeg" => content.ends_with(&[0xff, 0xd9]),
            "png" => content.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82"),
            "gif" => content.ends_with(b";"),
            "webp" => content[4..8] == ((content.len() - 8) as u32).to_le_bytes(),
            _ => false,
        };
        if !complete {
            return Err(Failure::MediaInvalid);
        }
        let mut reader = image::ImageReader::new(Cursor::new(content))
            .with_guessed_format()
            .map_err(|_| Failure::MediaInvalid)?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let image = reader.decode().map_err(|_| Failure::MediaInvalid)?;
        return Ok((
            Some(i64::from(image.width())),
            Some(i64::from(image.height())),
        ));
    }
    let matches = match ext {
        "pdf" => content.starts_with(b"%PDF-"),
        "wav" => content.get(0..4) == Some(b"RIFF") && content.get(8..12) == Some(b"WAVE"),
        "mp3" => {
            content.starts_with(b"ID3")
                || (content.len() > 1 && content[0] == 0xff && content[1] >= 0xe0)
        }
        "mp4" => content.get(4..8) == Some(b"ftyp"),
        "mov" => matches!(
            content.get(4..8),
            Some(b"ftyp" | b"moov" | b"mdat" | b"wide")
        ),
        "webm" => content.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        "doc" | "xls" => content.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"),
        "docx" | "xlsx" => matches!(
            content.get(..4),
            Some(b"PK\x03\x04" | b"PK\x05\x06" | b"PK\x07\x08")
        ),
        "ogg" => content.starts_with(b"OggS"),
        _ => false,
    };
    matches
        .then_some((None, None))
        .ok_or(Failure::MediaMagicMismatch)
}

fn text_field(value: Option<String>, max: usize) -> Option<String> {
    value.map(|value| {
        value
            .chars()
            .filter(|c| !c.is_control())
            .take(max)
            .collect()
    })
}

fn storage_name(ext: &str) -> String {
    format!("r3-{:032x}.{}", rand::random::<u128>(), ext)
}

async fn save(
    s: &App,
    staff: Staff,
    headers: &HeaderMap,
    input: UploadInput,
    image_only: bool,
) -> Result<Value> {
    let (filename, ext) = clean_filename(&input.filename)?;
    let kind = file_type(&ext).ok_or(Failure::MediaType)?;
    if image_only && kind != "image" {
        return Err(Failure::MediaType);
    }
    let storage_name = storage_name(&ext);
    let mime_type = canonical_mime(&ext);
    let (input, (width, height)) = tokio::task::spawn_blocking(move || {
        validate_content(&ext, kind, &input.content).map(|dimensions| (input, dimensions))
    })
    .await
    .map_err(|_| Failure::Internal)??;
    let title = text_field(input.title, 200);
    let alt_text = text_field(input.alt_text, 500);
    let description = text_field(input.description, 2000);
    let _guard = s.active_staff_lock(staff, headers).await?;
    let id =
        s.db.insert_media(NewMedia {
            category: "uploads",
            storage_name: &storage_name,
            filename: &filename,
            file_type: kind,
            mime_type,
            file_size: i64::try_from(input.content.len()).map_err(|_| Failure::MediaSize)?,
            title: title.as_deref(),
            alt_text: alt_text.as_deref(),
            description: description.as_deref(),
            width,
            height,
            sizes: None,
            content: &input.content,
            uploaded_by_id: Some(staff.id),
        })
        .await?;
    let record = s.db.media(id).await?.ok_or(Failure::Internal)?;
    let mut result = payload(&record);
    if let Some(category) = input.category.as_deref()
        && matches!(
            category,
            "image"
                | "video"
                | "audio"
                | "document"
                | "other"
                | "gallery"
                | "post-cover"
                | "avatar"
                | "cover"
        )
    {
        result["category"] = json!(category);
    }
    result["metadata"] = json!({"file_type":kind, "sizes":result["sizes"]});
    result["duration"] = Value::Null;
    result["storage"] = json!("local");
    result["is_active"] = json!(true);
    Ok(result)
}

fn payload(media: &MediaRecord) -> Value {
    let url = format!("/media/{}/{}", media.category, media.storage_name);
    let sizes = media
        .sizes
        .as_deref()
        .and_then(|value| serde_json::from_str::<Value>(value).ok());
    json!({
        "id": media.id,
        "file": url,
        "url": url,
        "filename": media.filename,
        "original_name": media.filename,
        "file_type": media.file_type,
        "category": media.file_type,
        "mime": media.mime_type,
        "mime_type": media.mime_type,
        "file_size": media.file_size,
        "size_bytes": media.file_size,
        "size": media.file_size,
        "title": media.title,
        "alt_text": media.alt_text,
        "description": media.description,
        "width": media.width,
        "height": media.height,
        "sizes": sizes,
        "thumbnail_url": url,
        "uploaded_by": media.uploaded_by_id.map(|id| json!({
            "id": id,
            "username": media.uploaded_by_username,
            "nickname": media.uploaded_by_nickname,
        })),
        "created_at": media.created_at,
        "updated_at": media.updated_at,
    })
}

pub(super) async fn upload_image(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    parts: Multipart,
) -> Result<Json<Value>> {
    let input = read_parts(parts, MAX_IMAGE_BYTES).await?;
    Ok(Json(save(&s, staff, &headers, input, true).await?))
}

async fn upload_library(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    parts: Multipart,
) -> Result<Json<Value>> {
    let input = read_parts(parts, MAX_LIBRARY_BYTES).await?;
    Ok(Json(save(&s, staff, &headers, input, false).await?))
}

async fn list(
    State(s): State<App>,
    _staff: Staff,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>> {
    let file_type = query
        .file_type
        .filter(|s| !s.is_empty())
        .or(query.category)
        .filter(|s| !s.is_empty());
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    if page < 1 || !(1..=100).contains(&page_size) {
        return Err(Failure::Invalid);
    }
    let sort_by = query.sort_by.as_deref().unwrap_or("created_at");
    let ascending = query.sort_order.as_deref() == Some("asc");
    let page =
        s.db.list_media(
            page,
            page_size,
            file_type.as_deref(),
            query.search.as_deref(),
            sort_by,
            ascending,
        )
        .await?;
    Ok(Json(json!({
        "items": page.items.iter().map(payload).collect::<Vec<_>>(),
        "total": page.total,
        "page": page.page,
        "page_size": page.page_size,
        "total_pages": page.total_pages,
    })))
}

async fn stats(State(s): State<App>, _staff: Staff) -> Result<Json<Value>> {
    let stats = s.db.media_stats().await?;
    let type_stats = stats
        .type_stats
        .iter()
        .map(|(kind, value)| {
            (
                kind.clone(),
                json!({"count": value.count, "size": value.size}),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let count = |kind: &str| stats.type_stats.get(kind).map_or(0, |value| value.count);
    Ok(Json(json!({
        "success": true,
        "data": {
            "total_count": stats.total_count,
            "total_size": stats.total_size,
            "type_stats": type_stats,
            "total_files": stats.total_count,
            "total_size_bytes": stats.total_size,
            "images": count("image"),
            "videos": count("video"),
            "audios": count("audio"),
            "documents": count("document"),
        },
        "message": "获取媒体库统计成功"
    })))
}

async fn detail(State(s): State<App>, _staff: Staff, Path(id): Path<i64>) -> Result<Json<Value>> {
    let media = s.db.media(id).await?.ok_or(Failure::Missing)?;
    Ok(Json(payload(&media)))
}

async fn update(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<UpdateRequest>,
) -> Result<Json<Value>> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    update_record(&s, id, input).await?;
    let media = s.db.media(id).await?.ok_or(Failure::Internal)?;
    Ok(Json(json!({
        "success": true,
        "message": "媒体信息已更新",
        "media": payload(&media),
    })))
}

async fn update_record(s: &App, id: i64, input: UpdateRequest) -> Result<()> {
    let title = text_field(input.title, 200);
    let alt_text = text_field(input.alt_text, 500);
    let description = text_field(input.description, 2000);
    if !s
        .db
        .update_media(
            id,
            title.as_deref(),
            alt_text.as_deref(),
            description.as_deref(),
        )
        .await?
    {
        return Err(Failure::Missing);
    }
    Ok(())
}

async fn delete_by_id(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Json<Value>> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    delete_record(&s, id).await?;
    Ok(Json(json!({"success":true,"message":"媒体文件已删除"})))
}

async fn delete_record(s: &App, id: i64) -> Result<()> {
    if s.db.delete_media(id).await? {
        Ok(())
    } else if s.db.media(id).await?.is_some() {
        Err(Failure::MediaInUse)
    } else {
        Err(Failure::Missing)
    }
}

async fn batch_delete(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Json(input): Json<BatchDeleteRequest>,
) -> Result<Json<Value>> {
    if input.ids.is_empty() || input.ids.len() > 100 || input.ids.iter().any(|id| *id <= 0) {
        return Err(Failure::InvalidBatch);
    }
    let requested = input.ids.into_iter().collect::<BTreeSet<_>>();
    let ids = requested.iter().copied().collect::<Vec<_>>();
    let _guard = s.active_staff_lock(staff, &headers).await?;
    let existing = s.db.existing_media_ids(&ids).await?;
    let existing_set = existing.iter().copied().collect::<BTreeSet<_>>();
    let missing = ids
        .iter()
        .copied()
        .filter(|id| !existing_set.contains(id))
        .collect::<Vec<_>>();
    let deleted_count = s.db.delete_media_batch(&existing).await?;
    let refused =
        s.db.existing_media_ids(&existing)
            .await?
            .into_iter()
            .map(|id| json!({"id": id, "reason":"媒体仍在使用中"}))
            .collect::<Vec<_>>();
    Ok(Json(json!({
        "success": true,
        "message": format!("已删除 {deleted_count} 个媒体文件"),
        "deleted_count": deleted_count,
        "refused": refused,
        "missing_ids": missing,
    })))
}

fn valid_path(category: &str, filename: &str) -> Result<()> {
    if category != "uploads"
        || filename.is_empty()
        || filename.contains(['/', '\\'])
        || filename.contains("..")
        || filename.chars().any(char::is_control)
    {
        return Err(Failure::PathTraversal);
    }
    Ok(())
}

async fn read(
    State(s): State<App>,
    Path((category, filename)): Path<(String, String)>,
) -> Result<Response> {
    valid_path(&category, &filename)?;
    let blob =
        s.db.media_blob(&category, &filename)
            .await?
            .ok_or(Failure::Missing)?;
    Response::builder()
        .status(Status::OK)
        .header(header::CONTENT_TYPE, blob.mime_type)
        .header(header::CACHE_CONTROL, "public, max-age=31536000")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(Body::from(blob.content))
        .map_err(|_| Failure::Internal)
}

async fn delete_by_path(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Path((category, filename)): Path<(String, String)>,
) -> Result<Json<Value>> {
    valid_path(&category, &filename)?;
    let _guard = s.active_staff_lock(staff, &headers).await?;
    let media =
        s.db.media_at_path(&category, &filename)
            .await?
            .ok_or(Failure::Missing)?;
    delete_record(&s, media.id).await?;
    Ok(Json(json!({"success":true,"message":"图片已删除"})))
}

const LIBRARY: &str = "/admin/media/library";

async fn upload_form(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Extension(l): Extension<Lang>,
    parts: Multipart,
) -> Result<Response> {
    let input = read_parts(parts, MAX_LIBRARY_BYTES).await?;
    save(&s, staff, &headers, input, false).await?;
    Ok(redirect(l, LIBRARY))
}

async fn update_form(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Extension(l): Extension<Lang>,
    Path(id): Path<i64>,
    Form(input): Form<UpdateRequest>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    update_record(&s, id, input).await?;
    Ok(redirect(l, LIBRARY))
}

async fn delete_form(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Extension(l): Extension<Lang>,
    Path(id): Path<i64>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    delete_record(&s, id).await?;
    Ok(redirect(l, LIBRARY))
}

#[derive(Deserialize)]
struct PageQuery {
    page: Option<u32>,
    search: Option<String>,
}

async fn library_page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _staff: Staff,
    Query(query): Query<PageQuery>,
) -> Result<Response> {
    let number = query.page.unwrap_or(1).max(1);
    let search = query.search.as_deref().unwrap_or("").trim();
    let page =
        s.db.list_media(
            number.into(),
            20,
            None,
            (!search.is_empty()).then_some(search),
            "created_at",
            false,
        )
        .await?;
    let more = page.page < page.total_pages && number < u32::MAX;
    Ok(Html(s.page(l).media_library(&page, search, number, more)).into_response())
}
