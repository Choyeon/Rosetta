use super::*;

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= 100
        && !name.contains(['<', '>'])
        && !name.chars().any(char::is_control)
}

fn fields(data: &Value, creating: bool) -> std::result::Result<FolderUpdate<'_>, &'static str> {
    if !data.is_object() {
        return Err("body");
    }
    let name = match &data["name"] {
        Value::String(s) if valid_name(s) => Some(s.as_str()),
        Value::Null if !creating => None,
        _ => return Err("body.name"),
    };
    let description = match &data["description"] {
        Value::String(s) if !s.contains('\0') => Some(s.as_str()),
        Value::Null => None,
        _ => return Err("body.description"),
    };
    let is_public = match data.get("is_public") {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Null) if !creating => None,
        None => None,
        _ => return Err("body.is_public"),
    };
    Ok(FolderUpdate {
        name,
        description,
        is_public,
    })
}

pub(super) async fn list(
    State(s): State<App>,
    uri: OriginalUri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    api.respond(
        async {
            let user = s.current(&headers).await?;
            let items = s.db.favorite_folders(&user).await?;
            Ok(json!({"items":items,"total":items.len()}))
        }
        .await,
    )
}

pub(super) async fn create(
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
    let input = match fields(&data, true) {
        Ok(v) => v,
        Err(key) => return api.invalid(key),
    };
    let Some(name) = input.name else {
        return api.invalid("body.name");
    };
    let public = input.is_public.unwrap_or_default();
    match s
        .db
        .create_favorite_folder(&user, name, input.description, public)
        .await
    {
        Ok(Some(id)) => {
            let folder =
                json!({"id":id,"name":name,"description":input.description,"is_public":public});
            if api.legacy {
                let message = api.lang.text(
                    "收藏夹创建成功",
                    "Folder created",
                    "フォルダーを作成しました",
                    "收藏夾建立成功",
                );
                api.respond(Ok(
                    json!({"success":true,"message":message,"folder":folder}),
                ))
            } else {
                api.respond(Ok(folder))
            }
        }
        Ok(None) => api.respond(Err(Failure::FolderMissing)),
        Err(e) => api.respond(Err(e.into())),
    }
}

pub(super) async fn update(
    State(s): State<App>,
    uri: OriginalUri,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    edit(
        s,
        Api::new(uri, &query, &headers),
        path,
        headers,
        Some(body),
    )
    .await
}
pub(super) async fn delete(
    State(s): State<App>,
    uri: OriginalUri,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    edit(s, Api::new(uri, &query, &headers), path, headers, None).await
}

async fn edit(
    s: App,
    api: Api,
    path: by_id::IdPath,
    headers: HeaderMap,
    body: Option<Body>,
) -> Response {
    let _guard = s.writes.lock().await;
    let user = match s.current(&headers).await {
        Ok(u) => u,
        Err(e) => return api.respond(Err(e)),
    };
    let Some(id) = path.ok().and_then(|Path(raw)| legacy_read::integer(&raw)) else {
        return api.respond(Err(Failure::Invalid));
    };
    let (change, message) = match &body {
        Some(Ok(Json(data))) => {
            let changes = match fields(data, false) {
                Ok(v) => v,
                Err(key) => return api.invalid(key),
            };
            (
                FolderEdit::Update(changes),
                api.lang.text(
                    "收藏夹更新成功",
                    "Folder updated",
                    "フォルダーを更新しました",
                    "收藏夾更新成功",
                ),
            )
        }
        Some(Err(_)) => return api.invalid("body"),
        None => (
            FolderEdit::Delete,
            api.lang.text(
                "收藏夹已删除",
                "Folder deleted",
                "フォルダーを削除しました",
                "收藏夾已刪除",
            ),
        ),
    };
    match s.db.edit_favorite_folder(&user, id, change, |_| true).await {
        Ok(true) => api.action(message),
        Ok(false) => api.respond(Err(Failure::FolderMissing)),
        Err(e) => api.respond(Err(e.into())),
    }
}

pub(super) fn stamp(reader: &User, id: i64, name: &str) -> String {
    history::edition(
        reader.id,
        &format!("folder/{id}/{name}"),
        reader.session_version,
    )
}

#[derive(Deserialize)]
pub(crate) struct Manage {
    action: String,
    folder_confirm: String,
    id: i64,
    name: Option<String>,
    page: u32,
    filter: i64,
}

pub(crate) async fn manage(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    headers: HeaderMap,
    Form(form): Form<Manage>,
) -> Response {
    let result: Result<()> = async {
        let _guard = s.writes.lock().await;
        let user = s.current(&headers).await?;
        let current = |name: &str| form.folder_confirm == stamp(&user, form.id, name);
        let name = || {
            form.name
                .as_deref()
                .map(str::trim)
                .filter(|v| valid_name(v))
                .ok_or(Failure::Invalid)
        };
        let done = match form.action.as_str() {
            "create" if form.id == 0 => {
                current("")
                    && s.db
                        .create_favorite_folder(&user, name()?, None, false)
                        .await?
                        .is_some()
            }
            "rename" => {
                s.db.edit_favorite_folder(
                    &user,
                    form.id,
                    FolderEdit::Update(FolderUpdate {
                        name: Some(name()?),
                        ..Default::default()
                    }),
                    current,
                )
                .await?
            }
            "delete" => {
                s.db.edit_favorite_folder(&user, form.id, FolderEdit::Delete, current)
                    .await?
            }
            _ => return Err(Failure::Invalid),
        };
        if !done {
            return Err(Failure::FavoriteChanged);
        }
        Ok(())
    }
    .await;
    match result {
        Ok(()) if form.action == "delete" && form.filter == form.id => redirect(lang, PAGE),
        Ok(()) => list_redirect(lang, form.page, form.filter),
        Err(e) => history::page_error(&s, lang, e),
    }
}
