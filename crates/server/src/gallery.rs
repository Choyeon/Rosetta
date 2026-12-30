mod pages;
use super::*;
use axum::routing::delete;
pub(super) use pages::routes;
use rosetta_database::gallery::{Album, AlbumFields, GalleryPage, Photo, PhotoFields};
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/gallery/albums", get(public_list))
        .route("/api/gallery/albums/{album_id}", get(public_detail))
        .route(
            "/api/admin/gallery/albums",
            get(admin_list).post(create_album),
        )
        .route(
            "/api/admin/gallery/albums/{album_id}",
            put(update_album).delete(delete_album),
        )
        .route(
            "/api/admin/gallery/albums/{album_id}/photos",
            get(list_photos),
        )
        .route("/api/admin/gallery/photos", post(create_photo))
        .route("/api/admin/gallery/photos/batch", delete(batch_delete))
        .route(
            "/api/admin/gallery/photos/{photo_id}",
            put(update_photo).delete(delete_photo),
        )
}

#[derive(Deserialize)]
struct List {
    page: Option<i64>,
    page_size: Option<i64>,
    is_published: Option<bool>,
}

impl List {
    fn bounds(&self) -> Result<(i64, i64)> {
        let page = self.page.unwrap_or(1);
        let size = self.page_size.unwrap_or(12);
        if page < 1 || !(1..=100).contains(&size) {
            return Err(Failure::Invalid);
        }
        Ok((page, size))
    }
}

async fn public_list(
    State(s): State<App>,
    Query(q): Query<List>,
) -> Result<Json<GalleryPage<Album>>> {
    let (page, size) = q.bounds()?;
    Ok(Json(s.db.albums(page, size, Some(true)).await?))
}

async fn admin_list(
    State(s): State<App>,
    _staff: Staff,
    Query(q): Query<List>,
) -> Result<Json<GalleryPage<Album>>> {
    let (page, size) = q.bounds()?;
    Ok(Json(s.db.albums(page, size, q.is_published).await?))
}

#[derive(Serialize)]
struct Detail {
    #[serde(flatten)]
    album: Album,
    photos: Vec<Photo>,
}

async fn detail(db: &Database, id: i64) -> Result<Detail> {
    let album = db.album(id, true).await?.ok_or(Failure::Missing)?;
    let photos = db.public_photos(id).await?;
    Ok(Detail { album, photos })
}

async fn public_detail(State(s): State<App>, Path(id): Path<i64>) -> Result<Json<Detail>> {
    Ok(Json(detail(&s.db, id).await?))
}

async fn list_photos(
    State(s): State<App>,
    _staff: Staff,
    Path(id): Path<i64>,
    Query(q): Query<List>,
) -> Result<Json<GalleryPage<Photo>>> {
    let (page, size) = q.bounds()?;
    let album = s.db.album(id, false).await?.ok_or(Failure::Missing)?;
    Ok(Json(s.db.album_photos(&album, page, size).await?))
}

// Missing keys preserve stored values. Explicit null clears only nullable fields.
fn supplied<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize, Default)]
struct AlbumInput {
    #[serde(default, deserialize_with = "supplied")]
    title: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    description: Option<Option<String>>,
    #[serde(default, deserialize_with = "supplied")]
    cover: Option<Option<String>>,
    #[serde(default, deserialize_with = "supplied")]
    sort_order: Option<i64>,
    #[serde(default, deserialize_with = "supplied")]
    is_published: Option<bool>,
}

#[derive(Deserialize, Default)]
struct PhotoInput {
    #[serde(default, deserialize_with = "supplied")]
    album_id: Option<i64>,
    #[serde(default, deserialize_with = "supplied")]
    title: Option<Option<String>>,
    #[serde(default, deserialize_with = "supplied")]
    description: Option<Option<String>>,
    url: Option<String>,
    original_url: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    sort_order: Option<i64>,
    media_id: Option<i64>,
    thumbnail_url: Option<String>,
}

fn text(value: Option<&str>, max: usize) -> Result<()> {
    if value.is_some_and(|v| v.chars().count() > max || v.contains(['<', '>', '\0'])) {
        return Err(Failure::Invalid);
    }
    Ok(())
}

fn image_url(url: &str) -> Result<()> {
    text(Some(url), 500)?;
    if url.is_empty()
        || url.contains('\\')
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(Failure::Invalid);
    }
    if url.starts_with('/') && !url.starts_with("//") {
        return Ok(());
    }
    users::link(url, true)?.ok_or(Failure::Invalid)?;
    Ok(())
}

async fn write_album(
    db: &Database,
    author: i64,
    id: Option<i64>,
    input: AlbumInput,
) -> Result<Album> {
    let old = match id {
        Some(id) => Some(db.album(id, false).await?.ok_or(Failure::Missing)?),
        None => None,
    };
    let old = old.as_ref();
    let title = input
        .title
        .as_deref()
        .or_else(|| old.map(|a| a.title.as_str()))
        .ok_or(Failure::Invalid)?;
    let sort_order = input
        .sort_order
        .unwrap_or_else(|| old.map_or(0, |a| a.sort_order));
    if title.trim().is_empty() || sort_order < 0 {
        return Err(Failure::Invalid);
    }
    let description = input.description.as_ref().map_or_else(
        || old.and_then(|a| a.description.as_deref()),
        Option::as_deref,
    );
    let cover = input
        .cover
        .as_ref()
        .map_or_else(|| old.and_then(|a| a.cover.as_deref()), Option::as_deref)
        .filter(|s| !s.is_empty());
    text(Some(title), 200)?;
    text(description, 2000)?;
    if let Some(url) = cover {
        image_url(url)?;
    }
    let fields = AlbumFields {
        title,
        description,
        cover,
        sort_order,
        is_published: input
            .is_published
            .unwrap_or_else(|| old.is_none_or(|a| a.is_published)),
    };
    let id = db
        .save_album(id, author, fields)
        .await?
        .ok_or(Failure::Missing)?;
    db.album(id, false).await?.ok_or(Failure::Missing)
}

async fn write_photo(db: &Database, id: Option<i64>, input: PhotoInput) -> Result<Photo> {
    let old = match id {
        Some(id) => Some(db.photo(id).await?.ok_or(Failure::Missing)?),
        None => None,
    };
    let old = old.as_ref();
    let album_id = input
        .album_id
        .or_else(|| old.map(|p| p.album_id))
        .ok_or(Failure::Invalid)?;
    let sort_order = input
        .sort_order
        .unwrap_or_else(|| old.map_or(0, |p| p.sort_order));
    if album_id < 1 || sort_order < 0 || input.media_id.is_some_and(|i| i < 1) {
        return Err(Failure::Invalid);
    }
    text(input.thumbnail_url.as_deref(), 500)?;
    if let Some(alias) = &input.original_url {
        image_url(alias)?;
    }
    let url = match (input.url.as_deref(), input.original_url.as_deref()) {
        (Some("") | None, Some(alias)) => alias,
        (Some(url), _) => url,
        (None, None) => old.map(|p| p.url.as_str()).ok_or(Failure::Invalid)?,
    };
    image_url(url)?;
    let title = input
        .title
        .as_ref()
        .map_or_else(|| old.and_then(|p| p.title.as_deref()), Option::as_deref);
    let description = input.description.as_ref().map_or_else(
        || old.and_then(|p| p.description.as_deref()),
        Option::as_deref,
    );
    text(title, 200)?;
    text(description, 2000)?;
    let fields = PhotoFields {
        title,
        description,
        url,
        album_id,
        sort_order,
    };
    let id = db.save_photo(id, fields).await?.ok_or(Failure::Missing)?;
    db.photo(id).await?.ok_or(Failure::Missing)
}

async fn create_album(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Json(input): Json<AlbumInput>,
) -> Result<(Status, Json<Album>)> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    Ok((
        Status::CREATED,
        Json(write_album(&s.db, staff.id, None, input).await?),
    ))
}

async fn update_album(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<AlbumInput>,
) -> Result<Json<Album>> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    Ok(Json(write_album(&s.db, staff.id, Some(id), input).await?))
}

async fn remove_album(db: &Database, id: i64) -> Result<()> {
    if !db.delete_album(id).await? {
        return Err(Failure::Missing);
    }
    Ok(())
}

async fn delete_album(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Json<Value>> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    remove_album(&s.db, id).await?;
    Ok(Json(json!({"success":true,"message":"相册已删除"})))
}

async fn create_photo(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Json(input): Json<PhotoInput>,
) -> Result<(Status, Json<Photo>)> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    Ok((
        Status::CREATED,
        Json(write_photo(&s.db, None, input).await?),
    ))
}

async fn update_photo(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<PhotoInput>,
) -> Result<Json<Photo>> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    Ok(Json(write_photo(&s.db, Some(id), input).await?))
}

async fn remove_photos(db: &Database, ids: &[i64]) -> Result<Vec<i64>> {
    let deleted = db.delete_photos(ids).await?;
    if deleted.is_empty() {
        return Err(Failure::Missing);
    }
    Ok(deleted)
}

async fn delete_photo(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Json<Value>> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    remove_photos(&s.db, &[id]).await?;
    Ok(Json(json!({"success":true,"message":"照片已删除"})))
}

#[derive(Deserialize)]
struct Batch {
    ids: BTreeSet<i64>,
}

async fn batch_delete(
    State(s): State<App>,
    staff: Staff,
    headers: HeaderMap,
    Json(batch): Json<Batch>,
) -> Result<Response> {
    if batch.ids.is_empty() {
        return Ok((
            Status::BAD_REQUEST,
            Json(json!({"detail":"请提供要删除的照片 ID"})),
        )
            .into_response());
    }
    let mut missing = batch.ids;
    let ids = missing.iter().copied().collect::<Vec<_>>();
    let _guard = s.active_staff_lock(staff, &headers).await?;
    let deleted = remove_photos(&s.db, &ids).await?;
    for id in &deleted {
        missing.remove(id);
    }
    let mut message = format!("已删除 {} 张照片", deleted.len());
    if !missing.is_empty() {
        message.push_str(&format!("，{} 个 ID 不存在", missing.len()));
    }
    Ok(Json(json!({"success":true,"message":message,"deleted_count":deleted.len(),"missing_ids":missing})).into_response())
}
