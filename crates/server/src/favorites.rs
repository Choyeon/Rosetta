//! Private bookmarks. Post actions use publication numbers, while deleting
//! one record uses its independent favorite ID, even during recycling.
use super::*;
use axum::body::HttpBody;
use axum::extract::{FromRequest, OriginalUri, rejection::JsonRejection};
use rosetta_database::{Favorite, FavoriteAction, FavoriteChange, FavoriteEdit, ReadingTarget};
use rosetta_database::{Filing, FolderEdit, FolderUpdate};
use serde_json::Value;
mod folders;
pub(super) use folders::manage;

#[derive(Clone, Copy)]
enum Modification {
    Note,
    Move,
    Update,
}

const PAGE: &str = "/account/favorites";
type Body = std::result::Result<Json<Value>, JsonRejection>;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/", get(list).post(add))
        .route("/post/{post_id}", axum::routing::delete(remove))
        .route(
            "/post/{post_id}/note",
            axum::routing::patch(modify).layer(Extension(Modification::Note)),
        )
        .route(
            "/post/{post_id}/folder",
            axum::routing::patch(modify).layer(Extension(Modification::Move)),
        )
        .route(
            "/{favorite_id}",
            axum::routing::put(modify)
                .layer(Extension(Modification::Update))
                .delete(remove_record),
        )
        .route("/folders", get(folders::list).post(folders::create))
        .route(
            "/folders/{folder_id}",
            axum::routing::put(folders::update).delete(folders::delete),
        )
        .route("/check", post(check))
}

#[derive(Clone, Copy)]
struct Api {
    lang: Lang,
    legacy: bool,
}

impl Api {
    fn new(uri: OriginalUri, query: &[(String, String)], h: &HeaderMap) -> Self {
        Self {
            lang: public::query_language(query, h),
            legacy: uri.0.path().starts_with("/api/favorites"),
        }
    }

    fn respond(self, result: Result<Value>) -> Response {
        match result {
            Ok(data) if self.legacy => Json(data).into_response(),
            Ok(data) => ok(data).into_response(),
            Err(e) => history::error(e, self.legacy, self.lang),
        }
    }

    fn invalid(self, field: &str) -> Response {
        legacy_read::invalid_parameters(
            self.legacy,
            self.lang,
            vec![json!({
                "field":field,"type":"value_error","message": Failure::Invalid.message(self.lang)
            })],
        )
    }

    fn action(self, message: &str) -> Response {
        if self.legacy {
            Json(json!({"success":true,"message":message})).into_response()
        } else {
            ok(json!({"message":message})).into_response()
        }
    }

    fn changed(self, result: Result<FavoriteChange>) -> Response {
        let (saved, message) = match result {
            Ok(FavoriteChange::Added) => (
                true,
                self.lang
                    .text("收藏成功", "Saved", "お気に入りに追加しました", "收藏成功"),
            ),
            Ok(FavoriteChange::Removed) => (
                false,
                self.lang.text(
                    "已取消收藏",
                    "Removed from favorites",
                    "お気に入りから削除しました",
                    "已取消收藏",
                ),
            ),
            Ok(FavoriteChange::MissingPost) => return self.respond(Err(Failure::Missing)),
            Ok(FavoriteChange::MissingFolder) => return self.respond(Err(Failure::FolderMissing)),
            Ok(FavoriteChange::Duplicate) => return self.respond(Err(Failure::AlreadySaved)),
            Ok(FavoriteChange::NotSaved) => return self.respond(Err(Failure::FavoriteMissing)),
            Err(e) => return self.respond(Err(e)),
        };
        if self.legacy {
            Json(json!({"success":true,"message":message})).into_response()
        } else {
            ok(json!({"is_favorited":saved})).into_response()
        }
    }
}

fn integer(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(legacy_read::integer))
}

fn valid_note(value: &str) -> bool {
    !value.contains('\0') && value.chars().count() <= 4096
}

fn note_value(value: &Value) -> Result<Option<&str>> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if valid_note(s) => Ok(Some(s)),
        _ => Err(Failure::Invalid),
    }
}

fn folder_value(value: &Value) -> Result<Option<i64>> {
    if value.is_null() {
        Ok(None)
    } else {
        integer(value).map(Some).ok_or(Failure::Invalid)
    }
}

async fn add(
    State(s): State<App>,
    uri: OriginalUri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let _guard = s.writes.lock().await;
    let user = match s.current(&headers).await {
        Ok(u) => u,
        Err(e) => return api.respond(Err(e)),
    };
    let Ok(Json(data)) = body else {
        return api.invalid("body");
    };
    let Some(id) = integer(&data["post_id"]) else {
        return api.invalid("body.post_id");
    };
    let Ok(folder_id) = folder_value(&data["folder_id"]) else {
        return api.invalid("body.folder_id");
    };
    let Ok(note) = note_value(&data["note"]) else {
        return api.invalid("body.note");
    };
    api.changed(
        s.db.change_favorite(
            &user,
            ReadingTarget::Id(id),
            FavoriteAction::Add { folder_id, note },
        )
        .await
        .map_err(Into::into),
    )
}

async fn modify(
    Extension(change): Extension<Modification>,
    State(s): State<App>,
    uri: OriginalUri,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    request: Request,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    // Read the body before acquiring the shared write lock. The old embedded
    // Body(None) supplies null for omitted fields, even on an empty request.
    let body = if api.legacy && request.body().is_end_stream() {
        Ok(Json(Value::Null))
    } else {
        Json::<Value>::from_request(request, &s).await
    };
    let _guard = s.writes.lock().await;
    let user = match s.current(&headers).await {
        Ok(u) => u,
        Err(e) => return api.respond(Err(e)),
    };
    let Some(id) = path.ok().and_then(|Path(raw)| legacy_read::integer(&raw)) else {
        return api.respond(Err(Failure::Invalid));
    };
    let Ok(Json(data)) = body else {
        return api.invalid("body");
    };
    if !(data.is_object() || api.legacy && data.is_null()) {
        return api.invalid("body");
    }
    // PATCH clears nulls. PUT ignores them, including a null folder.
    let field = match change {
        Modification::Note => "note",
        Modification::Move => "folder_id",
        Modification::Update => {
            if !api.legacy && data.get("note").is_none() && data.get("folder_id").is_none() {
                return api.invalid("body");
            }
            ""
        }
    };
    if !api.legacy && !field.is_empty() && data.get(field).is_none() {
        return api.invalid(&format!("body.{field}"));
    }
    if matches!(change, Modification::Note) {
        let Ok(note) = note_value(&data["note"]) else {
            return api.invalid("body.note");
        };
        return api.respond(match s.db.update_favorite_note(&user, id, note).await {
            Ok(Some(row)) => Ok(json!(row)),
            Ok(None) => Err(Failure::FavoriteMissing),
            Err(e) => Err(e.into()),
        });
    }
    let Ok(folder) = folder_value(&data["folder_id"]) else {
        return api.invalid("body.folder_id");
    };
    if matches!(change, Modification::Move) {
        return api.respond(match s.db.move_favorite_by_post(&user, id, folder).await {
            Ok(Filing::Saved(row)) => Ok(json!(row)),
            Ok(Filing::MissingFolder) => Err(Failure::FolderMissing),
            Ok(Filing::MissingFavorite) => Err(Failure::FavoriteMissing),
            Err(e) => Err(e.into()),
        });
    }
    let Ok(note) = note_value(&data["note"]) else {
        return api.invalid("body.note");
    };
    match s.db.update_favorite_by_id(&user, id, folder, note).await {
        Ok(Filing::Saved(())) => api.action(api.lang.text(
            "收藏更新成功",
            "Favorite updated",
            "お気に入りを更新しました",
            "收藏更新成功",
        )),
        Ok(Filing::MissingFolder) => api.respond(Err(Failure::FolderMissing)),
        Ok(Filing::MissingFavorite) => api.respond(Err(Failure::FavoriteMissing)),
        Err(e) => api.respond(Err(e.into())),
    }
}

async fn remove_record(
    State(s): State<App>,
    uri: OriginalUri,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let _guard = s.writes.lock().await;
    let user = match s.current(&headers).await {
        Ok(u) => u,
        Err(e) => return api.respond(Err(e)),
    };
    let Some(id) = path.ok().and_then(|Path(raw)| legacy_read::integer(&raw)) else {
        return api.respond(Err(Failure::Invalid));
    };
    api.changed(
        s.db.remove_favorite_by_id(&user, id)
            .await
            .map_err(Into::into),
    )
}

async fn remove(
    State(s): State<App>,
    uri: OriginalUri,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let _guard = s.writes.lock().await;
    let user = match s.current(&headers).await {
        Ok(u) => u,
        Err(e) => return api.respond(Err(e)),
    };
    let Some(id) = path.ok().and_then(|Path(raw)| legacy_read::integer(&raw)) else {
        return api.respond(Err(Failure::Invalid));
    };
    api.changed(
        s.db.change_favorite(&user, ReadingTarget::Id(id), FavoriteAction::Remove)
            .await
            .map_err(Into::into),
    )
}

async fn check(
    State(s): State<App>,
    uri: OriginalUri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let user = match s.current(&headers).await {
        Ok(u) => u,
        Err(e) => return api.respond(Err(e)),
    };
    let Ok(Json(data)) = body else {
        return api.invalid("body");
    };
    let Some(values) = data["post_ids"].as_array().filter(|v| v.len() <= 1000) else {
        return api.invalid("body.post_ids");
    };
    let mut ids = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let Some(id) = integer(value) else {
            return api.invalid(&format!("body.post_ids.{index}"));
        };
        ids.push(id);
    }
    let saved = match s.db.favorite_ids(&user, &ids).await {
        Ok(saved) => saved,
        Err(e) => return api.respond(Err(e.into())),
    };
    let favorites: serde_json::Map<_, _> = ids
        .into_iter()
        .map(|id| {
            let favorite = saved.get(&id);
            (
                id.to_string(),
                json!({"is_favorited":favorite.is_some(),"favorite_id":favorite}),
            )
        })
        .collect();
    api.respond(Ok(json!({"favorites":favorites})))
}

fn item(row: &Favorite, lang: Lang) -> Value {
    let category = row
        .category
        .as_ref()
        .map(|t| legacy_read::LocalizedTerm::new(t, lang));
    let minutes = row.word_count.saturating_add(299) / 300;
    json!({"id":row.id,"created_at":row.created_at,"folder_id":row.folder_id,"note":row.note,
        "post":{"id":row.post_id,"slug":row.slug,"title":row.title,"views":row.views,
        "category":category,"cover_image":null,"reading_time":minutes.max(1),
        "has_video":false,"has_audio":false,"has_embed":false,
        "is_password_protected":false,"published_at":row.published_at}})
}

async fn list(
    State(s): State<App>,
    uri: OriginalUri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let user = match s.current(&headers).await {
        Ok(u) => u,
        Err(e) => return api.respond(Err(e)),
    };
    let params = [
        legacy_read::parameter(&query, "page", 1, i64::MAX, api.lang),
        legacy_read::parameter(&query, "page_size", 20, 100, api.lang),
    ];
    let [Ok(page), Ok(size)] = params else {
        return legacy_read::invalid_parameters(
            api.legacy,
            api.lang,
            params
                .into_iter()
                .filter_map(std::result::Result::err)
                .collect(),
        );
    };
    let folder = match query.iter().rev().find(|(k, _)| k == "folder_id") {
        None => None,
        Some((_, raw)) => match legacy_read::integer(raw) {
            Some(n) => Some(n),
            None => return api.invalid("query.folder_id"),
        },
    };
    let list = match s.db.favorites(&user, page, size, folder).await {
        Ok(list) => list,
        Err(e) => return api.respond(Err(e.into())),
    };
    let items: Vec<_> = list.items.iter().map(|row| item(row, api.lang)).collect();
    api.respond(Ok(json!({"items":items,"total":list.total,"page":page,"page_size":size,"total_pages":list.total_pages})))
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    Extension(reader): Extension<User>,
    Query(query): Query<Vec<(String, String)>>,
) -> Response {
    let Ok(page) = legacy_read::parameter(&query, "page", 1, u32::MAX.into(), lang) else {
        return public::not_found(&s, lang);
    };
    let filter = match query.iter().rev().find(|(key, _)| key == "folder") {
        Some((_, raw)) => match legacy_read::integer(raw) {
            Some(id) if id >= 0 => id,
            _ => return public::not_found(&s, lang),
        },
        None => 0,
    };
    let folders = match s.db.favorite_folders(&reader).await {
        Ok(folders) => folders,
        Err(e) => return history::page_error(&s, lang, e.into()),
    };
    if filter != 0 && !folders.iter().any(|folder| folder.id == filter) {
        return redirect(lang, PAGE);
    }
    match s.db.favorites(&reader, page, 20, Some(filter)).await {
        Ok(list) if page > list.total_pages.max(1) => list_redirect(lang, 1, filter),
        Ok(list) => Html(s.page(lang).favorites(
            &list,
            page as u32,
            &folders,
            filter,
            |row| {
                edit_stamp(
                    reader.id,
                    row.id,
                    &row.slug,
                    row.generation,
                    row.note.as_deref(),
                    row.folder_id,
                )
            },
            |id, name| folders::stamp(&reader, id, name),
        ))
        .into_response(),
        Err(e) => history::page_error(&s, lang, e.into()),
    }
}

fn edit_stamp(
    reader: i64,
    id: i64,
    slug: &str,
    generation: i64,
    note: Option<&str>,
    folder: Option<i64>,
) -> String {
    // Slugs contain no slash. Distinguish an absent note from an empty string.
    let key = format!(
        "favorite/{id}/{slug}/{}/{}/{}",
        folder.unwrap_or_default(),
        note.is_some(),
        note.unwrap_or_default()
    );
    history::edition(reader, &key, generation)
}

#[derive(Deserialize)]
pub(super) struct EditForm {
    favorite_id: i64,
    confirm: String,
    page: u32,
    action: String,
    note: Option<String>,
    #[serde(default)]
    filter: i64,
    folder_id: Option<i64>,
}

pub(super) async fn edit(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    headers: HeaderMap,
    Form(form): Form<EditForm>,
) -> Response {
    let result: Result<()> = async {
        let _guard = s.writes.lock().await;
        let user = s.current(&headers).await?;
        let normalized = form.note.as_deref().map(|s| s.replace("\r\n", "\n"));
        let edit = match (form.action.as_str(), normalized.as_deref()) {
            ("move", None) => {
                let target = form.folder_id.filter(|&n| n >= 0).ok_or(Failure::Invalid)?;
                FavoriteEdit::Move((target != 0).then_some(target))
            }
            ("remove", None) => FavoriteEdit::Remove,
            ("note", Some(raw)) => {
                let note = raw.trim();
                if !valid_note(note) {
                    return Err(Failure::Invalid);
                }
                FavoriteEdit::Note((!note.is_empty()).then_some(note))
            }
            _ => return Err(Failure::Invalid),
        };
        let id = form.favorite_id;
        let changed =
            s.db.edit_visible_favorite(&user, id, edit, |slug, generation, note, folder| {
                form.confirm == edit_stamp(user.id, id, slug, generation, note, folder)
            })
            .await?;
        if !changed {
            return Err(Failure::FavoriteChanged);
        }
        Ok(())
    }
    .await;
    match result {
        Ok(()) => list_redirect(lang, form.page, form.filter),
        Err(e) => history::page_error(&s, lang, e),
    }
}

fn list_redirect(lang: Lang, page: u32, filter: i64) -> Response {
    redirect(
        lang,
        &rosetta_web::list_path(&rosetta_web::favorites_path(filter), page),
    )
}

#[derive(Deserialize)]
pub(super) struct Submission {
    slug: String,
    confirm: String,
    favorited: bool,
    page: Option<u32>,
}

pub(super) async fn submit(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    headers: HeaderMap,
    Form(form): Form<Submission>,
) -> Response {
    let result: Result<()> = async {
        let _guard = s.writes.lock().await;
        let user = s.current(&headers).await?;
        let target =
            history::target(&s, &user, &form.slug, false, Some(form.confirm.as_bytes())).await?;
        let action = if form.favorited {
            FavoriteAction::Add {
                folder_id: None,
                note: None,
            }
        } else {
            FavoriteAction::Remove
        };
        // A repeated native submission already in the desired state is safe.
        match s.db.change_favorite(&user, target, action).await? {
            FavoriteChange::MissingPost | FavoriteChange::MissingFolder => Err(Failure::Missing),
            _ => Ok(()),
        }
    }
    .await;
    if let Err(e) = result {
        return history::page_error(&s, lang, e);
    }
    if headers
        .get(header::ACCEPT)
        .is_some_and(|v| v == "application/json")
    {
        return ok(json!({"favorited":form.favorited})).into_response();
    }
    match form.page {
        Some(n) => list_redirect(lang, n, 0),
        None => redirect(lang, &rosetta_web::article_path(&form.slug)),
    }
}
