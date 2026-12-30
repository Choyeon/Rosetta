//! Legacy and versioned endpoints share write policies with the native forms.
use super::*;
use axum::{extract::rejection::FormRejection, http::Uri};
use profiles::present;
use rosetta_database::{Author, AuthorKey, Title, TitleFields, TitleText};
use serde::Deserializer;

const PAGE: &str = "/admin/users/titles";

pub(super) fn api() -> Router<App> {
    let mut api = Router::new();
    for root in ["/api/admin", "/api/v1/admin"] {
        api = api
            .route(&format!("{root}/titles"), get(index).post(create))
            .route(
                &format!("{root}/titles/{{id}}"),
                get(detail).put(edit).patch(edit).delete(delete),
            )
            .route(&format!("{root}/titles/assign"), post(assign))
            .route(
                &format!("{root}/users/{{id}}/title"),
                get(current).delete(remove),
            );
    }
    api
}

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(PAGE), get(page).post(create_form))
        .route(&l.path("/admin/users/titles/{id}"), post(edit_form))
        .route(
            &l.path("/admin/users/titles/{id}/delete"),
            post(delete_form),
        )
        .route(
            &l.path("/admin/users/{id}/title"),
            get(holder_page).post(assign_form),
        )
}

fn legacy(uri: &Uri) -> bool {
    uri.path().starts_with("/api/admin/")
}

fn response(uri: &Uri, data: impl Serialize) -> Response {
    if legacy(uri) {
        Json(data).into_response()
    } else {
        ok(data).into_response()
    }
}

fn entry(uri: &Uri, title: Title) -> serde_json::Value {
    let mut obj = json!(title);
    if legacy(uri)
        && let Some(fields) = obj.as_object_mut()
    {
        fields.remove("version");
    }
    obj
}

async fn index(State(s): State<App>, _: Staff, uri: Uri) -> Result<Response> {
    let list =
        s.db.titles()
            .await?
            .into_iter()
            .map(|t| entry(&uri, t))
            .collect::<Vec<_>>();
    Ok(response(&uri, list))
}
async fn detail(State(s): State<App>, _: Staff, uri: Uri, Path(id): Path<i64>) -> Result<Response> {
    Ok(response(&uri, entry(&uri, s.db.title(id).await?)))
}

// An omitted optional field is preserved. Explicit null clears its value.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Changes {
    #[serde(deserialize_with = "present")]
    version: Option<i64>,
    #[serde(deserialize_with = "present")]
    name: Option<TitleText>,
    #[serde(deserialize_with = "present")]
    color: Option<String>,
    #[serde(deserialize_with = "nullable")]
    icon: Option<Option<String>>,
    #[serde(deserialize_with = "nullable")]
    description: Option<Option<TitleText>>,
}

fn check_version(version: Option<i64>, legacy: bool, min: i64) -> Result<()> {
    if (!legacy && version.is_none()) || version.is_some_and(|v| v < min) {
        return Err(Failure::Invalid);
    }
    Ok(())
}

async fn save(
    s: &Service,
    actor: Staff,
    id: Option<i64>,
    input: Changes,
    legacy: bool,
) -> Result<Title> {
    let _guard = s.staff_lock(actor, None).await?;
    let (target, mut fields) = if let Some(id) = id {
        check_version(input.version, legacy, 1)?;
        let old = s.db.title(id).await?;
        if input.version.is_some_and(|v| v != old.version) {
            return Err(Failure::TitleChanged);
        }
        (Some((id, old.version)), old.badge.fields)
    } else {
        if input.version.is_some() {
            return Err(Failure::Invalid);
        }
        (
            None,
            TitleFields {
                name: TitleText::new(),
                color: "#3B82F6".into(),
                icon: None,
                description: None,
            },
        )
    };
    if let Some(name) = input.name {
        fields.name = name;
    }
    if let Some(color) = input.color {
        fields.color = color;
    }
    if let Some(icon) = input.icon {
        fields.icon = icon;
    }
    if let Some(description) = input.description {
        fields.description = description;
    }
    Ok(s.db.save_title(target, fields).await?)
}

async fn create(
    State(s): State<App>,
    actor: Staff,
    uri: Uri,
    Json(input): Json<Changes>,
) -> Result<Response> {
    let title = save(&s, actor, None, input, legacy(&uri)).await?;
    let status = if legacy(&uri) {
        Status::OK
    } else {
        Status::CREATED
    };
    Ok((status, response(&uri, entry(&uri, title))).into_response())
}
async fn edit(
    State(s): State<App>,
    actor: Staff,
    uri: Uri,
    Path(id): Path<i64>,
    Json(input): Json<Changes>,
) -> Result<Response> {
    let title = save(&s, actor, Some(id), input, legacy(&uri)).await?;
    Ok(response(&uri, entry(&uri, title)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    version: i64,
}

fn deletion(uri: &Uri, body: &Bytes, min: i64) -> Result<Option<i64>> {
    let version = if body.is_empty() {
        None
    } else {
        Some(
            serde_json::from_slice::<Version>(body)
                .map_err(|_| Failure::Invalid)?
                .version,
        )
    };
    check_version(version, legacy(uri), min)?;
    Ok(version)
}

async fn destroy(s: &Service, actor: Staff, id: i64, version: Option<i64>) -> Result<()> {
    let _guard = s.staff_lock(actor, None).await?;
    Ok(s.db.delete_title(id, version).await?)
}

async fn delete(
    State(s): State<App>,
    actor: Staff,
    uri: Uri,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Response> {
    destroy(&s, actor, id, deletion(&uri, &body, 1)?).await?;
    if legacy(&uri) {
        Ok(Status::NO_CONTENT.into_response())
    } else {
        Ok(ok(json!({"id":id})).into_response())
    }
}

async fn holder(s: &Service, viewer: &User, id: i64) -> Result<Author> {
    s.db.author(AuthorKey::Id(id), Some(viewer))
        .await?
        .ok_or(Failure::Missing)
}
async fn current(
    State(s): State<App>,
    headers: HeaderMap,
    uri: Uri,
    Path(id): Path<i64>,
) -> Result<Response> {
    let viewer = s.current(&headers).await?;
    let a = holder(&s, &viewer, id).await?;
    let mut data = json!({"user_id":a.id,"title":a.title});
    if !legacy(&uri) && viewer.role.staff() {
        data["version"] = json!(a.title_version);
    }
    Ok(response(&uri, data))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    user_id: i64,
    title_id: i64,
    #[serde(default, deserialize_with = "present")]
    version: Option<i64>,
    #[serde(default, deserialize_with = "present")]
    title_version: Option<i64>,
}

async fn change(
    s: &Service,
    actor: Staff,
    user_id: i64,
    version: Option<i64>,
    title: Option<i64>,
    title_version: Option<i64>,
) -> Result<i64> {
    let _guard = s.staff_lock(actor, None).await?;
    Ok(s.db
        .assign_title(user_id, version, title, title_version)
        .await?)
}

async fn assign(
    State(s): State<App>,
    actor: Staff,
    uri: Uri,
    headers: HeaderMap,
    Json(g): Json<Grant>,
) -> Result<Response> {
    check_version(g.version, legacy(&uri), 0)?;
    check_version(g.title_version, legacy(&uri), 1)?;
    let v = change(
        &s,
        actor,
        g.user_id,
        g.version,
        Some(g.title_id),
        g.title_version,
    )
    .await?;
    let mut data = json!({"message": language(&headers).text("称号分配成功","Title assigned.","称号を付与しました。","稱號分配成功"),"user_id":g.user_id,"title_id":g.title_id});
    if !legacy(&uri) {
        data["version"] = json!(v);
    }
    Ok(response(&uri, data))
}

async fn remove(
    State(s): State<App>,
    actor: Staff,
    uri: Uri,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Response> {
    let v = change(&s, actor, id, deletion(&uri, &body, 0)?, None, None).await?;
    let mut data = json!({"message":language(&headers).text("称号已移除","Title removed.","称号を解除しました。","稱號已移除"),"user_id":id});
    if !legacy(&uri) {
        data["version"] = json!(v);
    }
    Ok(response(&uri, data))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Editor {
    version: Option<i64>,
    name_zh: String,
    name_en: String,
    name_ja: String,
    name_zh_hant: String,
    description_zh: String,
    description_en: String,
    description_ja: String,
    description_zh_hant: String,
    icon: String,
    color: String,
}

impl Editor {
    fn fields(self) -> TitleFields {
        TitleFields {
            name: [
                ("zh".into(), self.name_zh),
                ("en".into(), self.name_en),
                ("ja".into(), self.name_ja),
                ("zh_Hant".into(), self.name_zh_hant),
            ]
            .into(),
            description: Some(
                [
                    ("zh".into(), self.description_zh),
                    ("en".into(), self.description_en),
                    ("ja".into(), self.description_ja),
                    ("zh_Hant".into(), self.description_zh_hant),
                ]
                .into(),
            ),
            icon: Some(self.icon),
            color: self.color.trim().to_owned(),
        }
    }
}

type Submitted<T> = std::result::Result<Form<T>, FormRejection>;

async fn catalogue(
    s: &Service,
    l: Lang,
    error: Option<Failure>,
    retry: Option<(i64, Option<i64>, &TitleFields)>,
) -> Result<Response> {
    if matches!(error, Some(Failure::Unauthorized)) {
        return Ok(redirect(l, "/login"));
    }
    if matches!(error, Some(Failure::Denied)) {
        return Err(Failure::Denied);
    }
    let titles = s.db.titles().await?;
    // Never attach the latest version to a stale edit after a validation error.
    let retry = retry.and_then(|(id, version, fields)| {
        (id == 0
            || titles
                .iter()
                .any(|t| t.badge.id == id && Some(t.version) == version))
        .then_some((id, fields))
    });
    Ok((
        error.map_or(Status::OK, |e| e.details().0),
        Html(
            s.page(l)
                .titles(&titles, error.map(|e| e.message(l)), retry),
        ),
    )
        .into_response())
}

async fn page(State(s): State<App>, Extension(l): Extension<Lang>, _: Staff) -> Result<Response> {
    catalogue(&s, l, None, None).await
}

async fn submit(
    s: &Service,
    l: Lang,
    actor: Staff,
    id: Option<i64>,
    input: Submitted<Editor>,
) -> Result<Response> {
    let Ok(Form(f)) = input else {
        return catalogue(s, l, Some(Failure::InvalidTitle), None).await;
    };
    let version = f.version;
    let fields = f.fields();
    let changes = Changes {
        version,
        name: Some(fields.name.clone()),
        color: (!fields.color.is_empty()).then(|| fields.color.clone()),
        icon: Some(fields.icon.clone()),
        description: Some(fields.description.clone()),
    };
    match save(s, actor, id, changes, false).await {
        Ok(t) => Ok(redirect(l, &format!("{PAGE}#title-{}", t.badge.id))),
        Err(e @ (Failure::TitleTaken | Failure::InvalidTitle)) => {
            catalogue(s, l, Some(e), Some((id.unwrap_or(0), version, &fields))).await
        }
        Err(e) => catalogue(s, l, Some(e), None).await,
    }
}

async fn create_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    input: Submitted<Editor>,
) -> Result<Response> {
    submit(&s, l, actor, None, input).await
}
async fn edit_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    Path(id): Path<i64>,
    input: Submitted<Editor>,
) -> Result<Response> {
    submit(&s, l, actor, Some(id), input).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirm {
    version: i64,
    confirm: String,
}

async fn delete_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    Path(id): Path<i64>,
    input: Submitted<Confirm>,
) -> Result<Response> {
    let result = match input {
        Ok(Form(c)) if c.confirm == "delete" => destroy(&s, actor, id, Some(c.version)).await,
        _ => Err(Failure::Invalid),
    };
    match result {
        Ok(()) => Ok(redirect(l, PAGE)),
        Err(e) => catalogue(&s, l, Some(e), None).await,
    }
}

async fn selection(
    s: &Service,
    l: Lang,
    user: &User,
    id: i64,
    error: Option<Failure>,
) -> Result<Response> {
    if matches!(error, Some(Failure::Unauthorized)) {
        return Ok(redirect(l, "/login"));
    }
    if matches!(error, Some(Failure::Denied)) {
        return Err(Failure::Denied);
    }
    let a = holder(s, user, id).await?;
    let titles = s.db.titles().await?;
    Ok((
        error.map_or(Status::OK, |e| e.details().0),
        Html(
            s.page(l)
                .assign_title(&a, &titles, error.map(|e| e.message(l))),
        ),
    )
        .into_response())
}

async fn holder_page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Extension(user): Extension<User>,
    Path(id): Path<i64>,
) -> Result<Response> {
    selection(&s, l, &user, id, None).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    version: i64,
    choice: String,
}

impl Choice {
    fn parse(&self) -> Result<(Option<i64>, Option<i64>)> {
        if self.choice == "none" {
            return Ok((None, None));
        }
        let (id, version) = self.choice.split_once(':').ok_or(Failure::Invalid)?;
        let positive = |s: &str| s.parse().ok().filter(|v| *v > 0).ok_or(Failure::Invalid);
        Ok((Some(positive(id)?), Some(positive(version)?)))
    }
}
async fn assign_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    Extension(user): Extension<User>,
    Path(id): Path<i64>,
    input: Submitted<Choice>,
) -> Result<Response> {
    let result = async {
        let Form(f) = input.map_err(|_| Failure::Invalid)?;
        let (title, expected) = f.parse()?;
        change(&s, actor, id, Some(f.version), title, expected).await
    }
    .await;
    match result {
        Ok(_) => Ok(redirect(l, &format!("/admin/users/{id}/title"))),
        Err(e) => selection(&s, l, &user, id, Some(e)).await,
    }
}
