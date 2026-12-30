//! Poll management and voting. The submitted metadata cannot replace choices.
use super::*;
use activities::{Body, Params, body, fields, flag, number, paged, viewer, window};
use announcements::{Issue, Outcome, now};
use rosetta_database::voting::{Change, Patch, Poll, Saved, Vote};
use serde_json::Value;

mod pages;
pub(super) use pages::routes;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/voting/polls", get(list).post(create))
        .route(
            "/api/voting/polls/{poll_id}",
            get(detail).put(update).delete(remove),
        )
        .route("/api/voting/polls/{poll_id}/vote", post(vote))
}

const MISSING: Issue = Issue::Missing("投票不存在");
fn id(raw: &str) -> Outcome<i64> {
    number(raw, "path.poll_id")
}

fn bad(message: &str) -> Response {
    (
        Status::BAD_REQUEST,
        Json(json!({"success":false,"error_code":"BAD_REQUEST","message":message})),
    )
        .into_response()
}

fn text(value: &Value, key: &str, max: usize, required: bool) -> Outcome<String> {
    let s = value.as_str().ok_or_else(|| Issue::field(key))?;
    if s.contains('\0') || required && s.trim().is_empty() || s.chars().count() > max {
        return Err(Issue::field(key));
    }
    Ok(s.to_owned())
}

fn validate(input: &Value, creating: bool) -> Outcome<(Patch, Vec<String>)> {
    let obj = fields(
        input,
        &[
            "title",
            "description",
            "post_id",
            "is_active",
            "allow_multiple",
            "show_results",
            "choices",
        ],
    )?;
    let boolean = |k: &str| {
        obj.get(k)
            .map(|v| v.as_bool().ok_or_else(|| Issue::field(k)))
            .transpose()
    };
    let patch = Patch {
        title: obj
            .get("title")
            .map(|v| text(v, "title", 200, true))
            .transpose()?,
        description: obj
            .get("description")
            .map(|v| {
                if v.is_null() {
                    Ok(None)
                } else {
                    text(v, "description", 500, false).map(Some)
                }
            })
            .transpose()?,
        post_id: obj
            .get("post_id")
            .map(|v| {
                if v.is_null() {
                    Ok(None)
                } else {
                    v.as_i64().map(Some).ok_or_else(|| Issue::field("post_id"))
                }
            })
            .transpose()?,
        is_active: boolean("is_active")?,
        allow_multiple: boolean("allow_multiple")?,
        show_results: boolean("show_results")?,
    };
    let choices = if creating {
        if patch.title.is_none() {
            return Err(Issue::field("title"));
        }
        let values = input["choices"]
            .as_array()
            .filter(|v| (2..=20).contains(&v.len()))
            .ok_or_else(|| Issue::field("choices"))?;
        values
            .iter()
            .map(|v| text(v, "choices", 200, true))
            .collect::<Outcome<Vec<_>>>()?
    } else {
        if obj.contains_key("choices") {
            return Err(Issue::field("choices"));
        }
        Vec::new()
    };
    Ok((patch, choices))
}

fn filter(q: &Params) -> Outcome<(Option<bool>, Option<i64>)> {
    let post = q
        .get("post_id")
        .map(|v| number(v, "query.post_id"))
        .transpose()?;
    if post.is_some_and(|n| n < 1) {
        return Err(Issue::Field("query.post_id".into()));
    }
    Ok((flag(q, "is_active")?, post))
}

async fn list(State(s): State<App>, h: HeaderMap, Query(q): Query<Params>) -> Outcome<Json<Value>> {
    let (page, size) = window(&q, 12)?;
    let (active, post) = filter(&q)?;
    let staff = viewer(&s, &h).await?.is_some_and(|u| u.role.staff());
    let (rows, total) =
        s.db.polls(active, post, staff, size, (page - 1) * size)
            .await?;
    Ok(paged(rows, total, page, size))
}

async fn get_poll(s: &Service, key: i64, staff: bool) -> Outcome<Json<Poll>> {
    s.db.poll(key, staff).await?.map(Json).ok_or(MISSING)
}
async fn detail(
    State(s): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Poll>> {
    let staff = viewer(&s, &h).await?.is_some_and(|u| u.role.staff());
    get_poll(&s, id(&raw)?, staff).await
}

async fn store(s: &Service, key: Option<i64>, v: &Value) -> Outcome<Saved> {
    let (patch, choices) = validate(v, key.is_none())?;
    let instant = now()?;
    let change = key.map_or(Change::Create(&choices, &instant), Change::Update);
    Ok(s.db.save_poll(change, &patch).await?)
}
async fn write(
    s: &Service,
    actor: Staff,
    h: &HeaderMap,
    key: Option<i64>,
    input: Body,
) -> Outcome<Response> {
    let _guard = s.active_staff_lock(actor, h).await?;
    match store(s, key, &body(input)?).await? {
        Saved::Missing => Err(MISSING),
        Saved::MissingPost => Ok(bad("绑定的文章不存在")),
        Saved::Id(key_id) => {
            let status = if key.is_none() {
                Status::CREATED
            } else {
                Status::OK
            };
            Ok((status, get_poll(s, key_id, true).await?).into_response())
        }
    }
}
async fn create(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    input: Body,
) -> Outcome<Response> {
    write(&s, actor?, &h, None, input).await
}
async fn update(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
    input: Body,
) -> Outcome<Response> {
    write(&s, actor?, &h, Some(id(&raw)?), input).await
}

async fn vote(
    State(s): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
    input: Body,
) -> Outcome<Response> {
    let key = id(&raw)?;
    let value = body(input)?;
    fields(&value, &["choice_ids"])?;
    let raw = value["choice_ids"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| Issue::field("choice_ids"))?;
    let ids = raw
        .iter()
        .map(|v| v.as_i64().ok_or_else(|| Issue::field("choice_ids")))
        .collect::<Outcome<Vec<_>>>()?;
    let user = viewer(&s, &h).await?.map(|u| u.id);
    Ok(match s.db.cast_vote(key, user, &ids).await? {
        Vote::Missing => return Err(MISSING),
        Vote::Ended => bad("投票已结束"),
        Vote::Duplicate => (
            Status::CONFLICT,
            Json(json!({"success":false,"error_code":"CONFLICT","message":"您已参与过该投票"})),
        )
            .into_response(),
        Vote::SingleOnly => bad("该投票只能选择一个选项"),
        Vote::BadChoice => bad("部分选项不存在"),
        Vote::Recorded => Json(json!({"success":true,"message":"投票成功"})).into_response(),
    })
}

async fn delete(s: &Service, key: i64) -> Outcome<()> {
    s.db.delete_poll(key).await?.then_some(()).ok_or(MISSING)
}
async fn remove(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    let _guard = s.active_staff_lock(actor?, &h).await?;
    delete(&s, id(&raw)?).await?;
    Ok(Json(json!({"success":true,"message":"投票已删除"})))
}
