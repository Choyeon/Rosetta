//! Public timeline and staff moderation share the same validated patch.
use super::*;
use announcements::{Issue, Outcome, now};
use axum::extract::rejection::JsonRejection;
use rosetta_database::activities::{Activity, Changes, Content, KINDS, Write};
use rosetta_web::{
    LANGUAGES,
    activities::{ADMIN, Filter, PUBLIC},
};
use serde_json::Value;
use std::collections::HashMap;

mod pages;
pub(super) use pages::routes;

pub(super) type Body = std::result::Result<Json<Value>, JsonRejection>;
pub(super) type Params = HashMap<String, String>;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/activities", get(list).post(publish))
        .route("/api/activities/{activity_id}/like", post(like))
        .route("/api/admin/activities", get(admin).post(create))
        .route(
            "/api/admin/activities/{activity_id}",
            put(update).delete(remove),
        )
        .route("/api/admin/activities/{activity_id}/toggle", put(toggle))
}

pub(super) fn body(input: Body) -> Outcome<Value> {
    input
        .map(|Json(v)| v)
        .map_err(|_| Issue::Field("body".into()))
}

pub(super) fn number(raw: &str, field: &str) -> Outcome<i64> {
    legacy_read::integer(raw).ok_or_else(|| Issue::Field(field.into()))
}

pub(super) fn window(q: &Params, size: i64) -> Outcome<(i64, i64)> {
    let page = q
        .get("page")
        .map(|v| number(v, "query.page"))
        .transpose()?
        .unwrap_or(1);
    let size = q
        .get("page_size")
        .map(|v| number(v, "query.page_size"))
        .transpose()?
        .unwrap_or(size);
    if !(1..=100).contains(&size) {
        return Err(Issue::Field("query.page_size".into()));
    }
    if page < 1 || (page - 1).checked_mul(size).is_none() {
        return Err(Issue::Field("query.page".into()));
    }
    Ok((page, size))
}

pub(super) fn flag(q: &Params, key: &str) -> Outcome<Option<bool>> {
    q.get(key)
        .map(|v| match v.to_ascii_lowercase().as_str() {
            "true" | "1" | "on" | "yes" | "t" | "y" => Ok(true),
            "false" | "0" | "off" | "no" | "f" | "n" => Ok(false),
            _ => Err(Issue::Field(format!("query.{key}"))),
        })
        .transpose()
}

pub(super) fn paged(rows: impl Serialize, total: i64, page: i64, size: i64) -> Json<Value> {
    Json(
        json!({"items":rows,"total":total,"page":page,"page_size":size,"total_pages":pages_count(total,size)}),
    )
}
pub(super) fn pages_count(total: i64, size: i64) -> i64 {
    total / size + i64::from(total % size != 0)
}

pub(super) async fn viewer(s: &Service, h: &HeaderMap) -> Result<Option<User>> {
    match s.current(h).await {
        Ok(user) => Ok(Some(user)),
        Err(Failure::Unauthorized) => Ok(None),
        Err(e) => Err(e),
    }
}

fn filter(q: &Params, admin: bool) -> Outcome<Filter> {
    let kind = q.get("type").map(String::as_str);
    if admin && kind.is_some_and(|v| !KINDS.contains(&v)) {
        return Err(Issue::Field("query.type".into()));
    }
    Ok(Filter {
        kind: kind
            .map(str::trim)
            .filter(|v| KINDS.contains(v))
            .map(str::to_owned),
        published: if admin {
            flag(q, "is_published")?
        } else {
            Some(true)
        },
    })
}

async fn fetch(s: &Service, f: &Filter, page: i64, size: i64) -> Outcome<(Vec<Activity>, i64)> {
    Ok(s.db
        .activities(f.published, f.kind.as_deref(), size, (page - 1) * size)
        .await?)
}

async fn list(State(s): State<App>, Query(q): Query<Params>, h: HeaderMap) -> Outcome<Json<Value>> {
    let (page, size) = window(&q, 10)?;
    let (rows, total) = fetch(&s, &filter(&q, false)?, page, size).await?;
    let l = public::detail_language(q.get("lang").map(String::as_str), &h);
    let localized = rows
        .iter()
        .map(|row| {
            let mut data = json!(row);
            data["content"] = json!(row.content.text(LANGUAGES[l as usize].0));
            data
        })
        .collect::<Vec<_>>();
    Ok(paged(localized, total, page, size))
}

async fn admin(
    State(s): State<App>,
    actor: Result<Staff>,
    Query(q): Query<Params>,
) -> Outcome<Json<Value>> {
    actor?;
    let (page, size) = window(&q, 10)?;
    let (rows, total) = fetch(&s, &filter(&q, true)?, page, size).await?;
    Ok(paged(rows, total, page, size))
}

pub(super) fn fields<'a>(
    v: &'a Value,
    allowed: &[&str],
) -> Outcome<&'a serde_json::Map<String, Value>> {
    let map = v.as_object().ok_or_else(|| Issue::Field("body".into()))?;
    if let Some(key) = map.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(Issue::field(key));
    }
    Ok(map)
}

fn changes(input: Value, new: bool) -> Outcome<Changes> {
    let obj = fields(&input, &["type", "is_published", "content"])?;
    let kind = obj
        .get("type")
        .map(|v| {
            v.as_str()
                .filter(|v| KINDS.contains(v))
                .map(str::to_owned)
                .ok_or_else(|| Issue::field("type"))
        })
        .transpose()?;
    let is_published = obj
        .get("is_published")
        .map(|v| v.as_bool().ok_or_else(|| Issue::field("is_published")))
        .transpose()?;
    let content = if let Some(value) = obj.get("content") {
        let data: Content =
            serde_json::from_value(value.clone()).map_err(|_| Issue::field("content"))?;
        if data.values().any(|s| s.chars().count() > 1000) {
            return Err(Issue::Invalid("动态内容过长（每种语言最多 1000 字）"));
        }
        if data.values().all(|s| s.trim().is_empty())
            || data
                .iter()
                .any(|(k, v)| !LANGUAGES.iter().any(|l| l.0 == k) || v.contains('\0'))
        {
            return Err(Issue::field("content"));
        }
        Some(data)
    } else if new {
        return Err(Issue::field("content"));
    } else {
        None
    };
    Ok(Changes {
        content,
        kind,
        is_published,
    })
}

const MISSING: Issue = Issue::Missing("动态不存在");
fn id(raw: &str) -> Outcome<i64> {
    number(raw, "path.activity_id")
}

async fn save(s: &Service, op: Write) -> Outcome<Activity> {
    s.db.write_activity(op, &now()?).await?.ok_or(MISSING)
}

async fn publish(State(s): State<App>, h: HeaderMap, input: Body) -> Outcome<Response> {
    let _guard = s.writes.lock().await;
    let Some(user) = viewer(&s, &h).await? else {
        return Ok((Status::UNAUTHORIZED,Json(json!({"success":false,"error_code":"AUTH_REQUIRED","message":"请先登录后再发布动态"}))).into_response());
    };
    let row = save(
        &s,
        Write::New {
            author_id: user.id,
            fields: changes(body(input)?, true)?,
        },
    )
    .await?;
    Ok((Status::CREATED, Json(row)).into_response())
}

async fn increment(s: &Service, key: i64) -> Outcome<()> {
    s.db.like_activity(key, &now()?)
        .await?
        .then_some(())
        .ok_or(MISSING)
}

async fn like(State(s): State<App>, Path(raw): Path<String>) -> Outcome<Json<Value>> {
    increment(&s, id(&raw)?).await?;
    Ok(Json(json!({"success":true,"message":"点赞成功"})))
}

async fn create(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    input: Body,
) -> Outcome<(Status, Json<Activity>)> {
    let actor = actor?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    let row = save(
        &s,
        Write::New {
            author_id: actor.id,
            fields: changes(body(input)?, true)?,
        },
    )
    .await?;
    Ok((Status::CREATED, Json(row)))
}

async fn update(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
    input: Body,
) -> Outcome<Json<Activity>> {
    let _guard = s.active_staff_lock(actor?, &h).await?;
    Ok(Json(
        save(&s, Write::Edit(id(&raw)?, changes(body(input)?, false)?)).await?,
    ))
}
async fn toggle(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Activity>> {
    let _guard = s.active_staff_lock(actor?, &h).await?;
    Ok(Json(save(&s, Write::Toggle(id(&raw)?)).await?))
}
async fn delete(s: &Service, key: i64) -> Outcome<()> {
    s.db.delete_activity(key)
        .await?
        .then_some(())
        .ok_or(MISSING)
}
async fn remove(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    let _guard = s.active_staff_lock(actor?, &h).await?;
    delete(&s, id(&raw)?).await?;
    Ok(Json(json!({"success":true,"message":"动态已删除"})))
}
