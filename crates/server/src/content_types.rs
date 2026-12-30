use super::*;
use pages::model::{Body, Outcome, Payload, Problem, payload};
use rosetta_database::content_types::{ContentType, Definition, Removal};
use rosetta_web::content_types::PATH;
use serde_json::Value;

const MISSING: &str = "内容类型不存在";
const STALE: &str = "内容类型已变更，请刷新后重试";

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/content-types", get(public_list))
        .route("/api/admin/content-types", get(list).post(create))
        .route("/api/admin/content-types/{key}", put(update).delete(remove))
}

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new().route(&l.path(PATH), get(panel).post(submit))
}

async fn public_list(State(s): State<App>) -> Result<Json<Vec<Definition>>> {
    Ok(Json(
        s.db.content_types()
            .await?
            .into_iter()
            .map(|row| row.definition)
            .collect(),
    ))
}

async fn list(State(s): State<App>, actor: Result<Staff>) -> Outcome<Json<Vec<ContentType>>> {
    actor?;
    Ok(Json(s.db.content_types().await?))
}

fn apply(prior: Option<&ContentType>, patch: Payload) -> Outcome<Definition> {
    let mut data = prior.map_or_else(|| json!({}), |row| json!(row.definition));
    for (key, value) in patch {
        match key.as_str() {
            "key" if prior.is_none() => {}
            "name" | "icon" | "description" => {}
            "fields" if prior.is_some() && value.is_null() => {
                return Err(Problem::Conflict(
                    "字段定义不能设为空，如需清空请传空数组".into(),
                ));
            }
            "fields" => {}
            _ => return Err(Problem::field(&key)),
        }
        data[key] = value;
    }
    for name in ["key", "name"] {
        if !data[name].is_string() {
            return Err(Problem::field(name));
        }
    }
    for name in ["icon", "description"] {
        if !(data[name].is_string() || data[name].is_null()) {
            return Err(Problem::field(name));
        }
    }
    let mut result: Definition =
        serde_json::from_value(data).map_err(|_| Problem::field("fields"))?;
    result.validate().map_err(Problem::field)?;
    Ok(result)
}

async fn load(s: &Service, key: &str, expected: Option<(i64, i64)>) -> Outcome<ContentType> {
    let row =
        s.db.content_type(key)
            .await?
            .ok_or(Problem::Missing(MISSING))?;
    if expected.is_some_and(|v| v != (row.id, row.revision)) {
        return Err(Problem::Conflict(STALE.into()));
    }
    Ok(row)
}

async fn save(
    s: &Service,
    a: Staff,
    h: &HeaderMap,
    key: Option<&str>,
    patch: Payload,
    expected: Option<(i64, i64)>,
) -> Outcome<ContentType> {
    let _guard = s.active_staff_lock(a, h).await?;
    let prior = match key {
        Some(key) => Some(load(s, key, expected).await?),
        None => None,
    };
    let data = apply(prior.as_ref(), patch)?;
    let saved =
        s.db.save_content_type(&data, prior.map(|r| (r.id, r.revision)))
            .await?
            .ok_or_else(|| {
                Problem::Conflict(if key.is_some() {
                    STALE.into()
                } else {
                    format!("内容类型 key 已存在：{}", data.key)
                })
            })?;
    s.changed();
    Ok(saved)
}

async fn delete(
    s: &Service,
    a: Staff,
    h: &HeaderMap,
    key: &str,
    expected: Option<(i64, i64)>,
) -> Outcome<()> {
    let _guard = s.active_staff_lock(a, h).await?;
    let row = load(s, key, expected).await?;
    match s.db.delete_content_type(row.id, row.revision).await? {
        Removal::InUse(n) => Err(Problem::InUse(n)),
        Removal::Missing => Err(Problem::Missing(MISSING)),
        Removal::Deleted => {
            s.changed();
            Ok(())
        }
    }
}

async fn create(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    input: Body,
) -> Outcome<(Status, Json<ContentType>)> {
    Ok((
        Status::CREATED,
        Json(save(&s, actor?, &h, None, payload(input)?, None).await?),
    ))
}

async fn update(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(key): Path<String>,
    input: Body,
) -> Outcome<Json<ContentType>> {
    Ok(Json(
        save(&s, actor?, &h, Some(&key), payload(input)?, None).await?,
    ))
}

async fn remove(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> Outcome<Json<Value>> {
    delete(&s, actor?, &h, &key, None).await?;
    Ok(Json(json!({"success":true,"message":"内容类型已删除"})))
}

async fn render(s: &Service, l: Lang, status: Status) -> Result<Response> {
    let rows = s.db.content_types().await?;
    Ok((
        status,
        Html(s.page(l).content_types(&rows, status.as_u16())),
    )
        .into_response())
}

async fn panel(State(s): State<App>, _: Staff, Extension(l): Extension<Lang>) -> Result<Response> {
    render(&s, l, Status::OK).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    action: String,
    key: String,
    id: Option<i64>,
    revision: Option<i64>,
    name: Option<String>,
    icon: Option<String>,
    description: Option<String>,
    fields: Option<String>,
    confirm: Option<String>,
}

async fn edit(s: &Service, a: Staff, h: &HeaderMap, form: Edit) -> Outcome<()> {
    let expected = form.id.zip(form.revision);
    let mut patch = Payload::new();
    let key = match form.action.as_str() {
        "create" if form.id.is_none() && form.revision.is_none() => {
            patch.insert("key".into(), json!(form.key));
            None
        }
        "update" if expected.is_some() => Some(form.key.as_str()),
        "delete" if expected.is_some() && form.confirm.as_deref() == Some("yes") => {
            return delete(s, a, h, &form.key, expected).await;
        }
        _ => return Err(Problem::field("action")),
    };
    patch.insert("name".into(), json!(form.name));
    patch.insert("icon".into(), json!(form.icon.filter(|s| !s.is_empty())));
    patch.insert(
        "description".into(),
        json!(form.description.filter(|s| !s.is_empty())),
    );
    let fields = serde_json::from_str(form.fields.as_deref().unwrap_or(""))
        .map_err(|_| Problem::field("fields"))?;
    patch.insert("fields".into(), fields);
    save(s, a, h, key, patch, expected).await?;
    Ok(())
}

async fn submit(
    State(s): State<App>,
    a: Staff,
    h: HeaderMap,
    Extension(l): Extension<Lang>,
    Form(form): Form<Edit>,
) -> Result<Response> {
    match edit(&s, a, &h, form).await {
        Ok(()) => Ok(Redirect::to(&l.path(PATH)).into_response()),
        Err(Problem::Service(e)) => Err(e),
        Err(problem) => render(&s, l, problem.status()).await,
    }
}
