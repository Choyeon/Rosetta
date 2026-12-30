use super::*;
use axum::extract::{Multipart, RawForm};
use rosetta_web::gallery::{GalleryManager, SelectedAlbum};

const MANAGE: &str = "/admin/media/gallery";

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path("/gallery"), get(public))
        .route(&l.path(MANAGE), get(manage))
        .route(&l.path("/admin/media/gallery/albums"), post(add_album))
        .route(
            &l.path("/admin/media/gallery/albums/{id}"),
            post(edit_album),
        )
        .route(
            &l.path("/admin/media/gallery/albums/{id}/delete"),
            post(drop_album),
        )
        .route(
            &l.path("/admin/media/gallery/albums/{id}/upload"),
            post(upload).layer(DefaultBodyLimit::max(media::MAX_IMAGE_BYTES + 64 * 1024)),
        )
        .route(&l.path("/admin/media/gallery/photos"), post(add_photo))
        .route(
            &l.path("/admin/media/gallery/photos/{id}"),
            post(edit_photo),
        )
        .route(
            &l.path("/admin/media/gallery/photos/{id}/cover"),
            post(cover),
        )
        .route(&l.path("/admin/media/gallery/photos/batch"), post(remove))
}

#[derive(Deserialize)]
struct GalleryQuery {
    page: Option<u32>,
    album: Option<i64>,
    photo: Option<usize>,
}

async fn public(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Query(q): Query<GalleryQuery>,
) -> Result<Response> {
    let page = q.page.unwrap_or(1).max(1);
    let albums = s.db.albums(page.into(), 12, Some(true)).await?;
    if i64::from(page) > albums.total_pages.max(1) {
        return Ok((
            Status::MOVED_PERMANENTLY,
            [(header::LOCATION, l.path("/gallery"))],
        )
            .into_response());
    }
    let selected = match q.album {
        Some(id) => match detail(&s.db, id).await {
            Ok(d) => Some(d),
            Err(Failure::Missing) => {
                return Ok((Status::NOT_FOUND, Html(s.page(l).missing())).into_response());
            }
            Err(e) => return Err(e),
        },
        None => None,
    };
    let selected = selected.as_ref().map(|d| (&d.album, d.photos.as_slice()));
    Ok(Html(s.page(l).gallery(&albums, selected, q.photo)).into_response())
}

#[derive(Deserialize)]
struct AdminQuery {
    album: Option<i64>,
    albums_page: Option<u32>,
    photos_page: Option<u32>,
    page: Option<u32>,
    search: Option<String>,
}

async fn manage(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Query(q): Query<AdminQuery>,
) -> Result<Html<String>> {
    let albums =
        s.db.albums(q.albums_page.unwrap_or(1).max(1).into(), 12, None)
            .await?;
    let selected = if let Some(id) = q.album {
        let album = s.db.album(id, false).await?.ok_or(Failure::Missing)?;
        let photos =
            s.db.album_photos(&album, q.photos_page.unwrap_or(1).max(1).into(), 24)
                .await?;
        Some(SelectedAlbum { album, photos })
    } else {
        None
    };
    let page = q.page.unwrap_or(1).max(1);
    let search = q.search.as_deref().unwrap_or("").trim();
    let images =
        s.db.list_media(
            page.into(),
            20,
            Some("image"),
            (!search.is_empty()).then_some(search),
            "created_at",
            false,
        )
        .await?;
    let more = images.page < images.total_pages && page < u32::MAX;
    Ok(Html(s.page(l).media_gallery(
        &images,
        search,
        page,
        more,
        &GalleryManager { albums, selected },
    )))
}

fn back(l: Lang, id: i64) -> Response {
    redirect(l, &format!("{MANAGE}?album={id}"))
}

async fn add_album(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    headers: HeaderMap,
    Form(input): Form<AlbumInput>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    let a = write_album(&s.db, staff.id, None, input).await?;
    Ok(back(l, a.id))
}
async fn edit_album(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(input): Form<AlbumInput>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    write_album(&s.db, staff.id, Some(id), input).await?;
    Ok(back(l, id))
}
async fn drop_album(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    remove_album(&s.db, id).await?;
    Ok(redirect(l, MANAGE))
}
async fn add_photo(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    headers: HeaderMap,
    Form(input): Form<PhotoInput>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    let p = write_photo(&s.db, None, input).await?;
    Ok(back(l, p.album_id))
}
async fn edit_photo(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(input): Form<PhotoInput>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    let p = write_photo(&s.db, Some(id), input).await?;
    Ok(back(l, p.album_id))
}
async fn cover(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(staff, &headers).await?;
    let photo = s.db.photo(id).await?.ok_or(Failure::Missing)?;
    write_album(
        &s.db,
        staff.id,
        Some(photo.album_id),
        AlbumInput {
            cover: Some(Some(photo.url)),
            ..Default::default()
        },
    )
    .await?;
    Ok(back(l, photo.album_id))
}
async fn upload(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    parts: Multipart,
) -> Result<Response> {
    let album = s.db.album(id, false).await?.ok_or(Failure::Missing)?;
    let Json(item) = media::upload_image(State(s.clone()), staff, headers.clone(), parts).await?;
    // Uploading may take time. Recheck the session before linking the library item.
    let _guard = s.active_staff_lock(staff, &headers).await?;
    let input = PhotoInput {
        album_id: Some(id),
        url: item["url"].as_str().map(str::to_owned),
        sort_order: Some(album.photo_count),
        ..Default::default()
    };
    write_photo(&s.db, None, input).await?;
    Ok(back(l, id))
}
async fn remove(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    headers: HeaderMap,
    RawForm(raw): RawForm,
) -> Result<Response> {
    let mut ids = Vec::new();
    let mut album = None;
    for (key, value) in url::form_urlencoded::parse(&raw) {
        let id = value.parse::<i64>().map_err(|_| Failure::Invalid)?;
        match key.as_ref() {
            "album_id" => album = Some(id),
            "ids" => ids.push(id),
            _ => return Err(Failure::Invalid),
        }
    }
    let album = album.ok_or(Failure::Invalid)?;
    if ids.is_empty() || ids.len() > 24 {
        return Err(Failure::Invalid);
    }
    let _guard = s.active_staff_lock(staff, &headers).await?;
    remove_photos(&s.db, &ids).await?;
    Ok(back(l, album))
}
