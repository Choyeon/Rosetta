//! Guestbook API and native forms share submission, visibility and moderation.
use super::*;
use activities::{Params, pages_count, viewer, window};
use announcements::Issue;
use axum::{
    extract::{ConnectInfo, rejection::JsonRejection},
    routing::{MethodRouter, delete},
};
use rosetta_database::guestbook::{Action, Entry, Filter, Moderated, Submission};
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};

mod pages;
pub(super) use pages::routes;
mod submission;
use submission::Input;
pub(super) use submission::Limits;

type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;
type Payload<T> = std::result::Result<Json<T>, JsonRejection>;
type Outcome<T> = std::result::Result<T, Error>;

fn address(peer: Peer) -> IpAddr {
    peer.map_or(IpAddr::from([0; 4]), |Extension(ConnectInfo(addr))| {
        addr.ip().to_canonical()
    })
}

pub(super) fn api() -> Router<App> {
    let action = |action: Action| -> MethodRouter<App> { post(single).layer(Extension(action)) };
    Router::new()
        .route("/api/guestbook", get(list).post(publish))
        .route(rosetta_web::guestbook::SCRIPT, get(pages::captcha))
        .route("/api/guestbook/{entry_id}/like", post(like))
        .route("/api/admin/guestbook", get(admin))
        .route("/api/admin/guestbook/batch", post(batch))
        .route(
            "/api/admin/guestbook/{entry_id}",
            delete(single).layer(Extension(Action::Delete)),
        )
        .route(
            "/api/admin/guestbook/{entry_id}/approve",
            action(Action::Approve),
        )
        .route(
            "/api/admin/guestbook/{entry_id}/feature",
            action(Action::Feature),
        )
        .route("/api/admin/guestbook/{entry_id}/pin", action(Action::Pin))
        .route(
            "/api/admin/guestbook/{entry_id}/reject",
            action(Action::Reject),
        )
        .route("/api/admin/guestbook/{entry_id}/spam", action(Action::Spam))
}

#[derive(Debug)]
enum Error {
    Issue(Issue),
    Disabled,
    Missing,
    Frequent,
    Limit(u64),
}

impl From<Issue> for Error {
    fn from(e: Issue) -> Self {
        Self::Issue(e)
    }
}
impl From<Failure> for Error {
    fn from(e: Failure) -> Self {
        Self::Issue(e.into())
    }
}
impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        Self::Issue(e.into())
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message, delay) = match self {
            Self::Issue(issue) => return issue.into_response(),
            Self::Disabled => (
                Status::FORBIDDEN,
                "GUESTBOOK_DISABLED",
                "留言板已关闭",
                None,
            ),
            Self::Missing => (
                Status::NOT_FOUND,
                "GUESTBOOK_ENTRY_NOT_FOUND",
                "留言不存在",
                None,
            ),
            Self::Frequent => (
                Status::TOO_MANY_REQUESTS,
                "TOO_FREQUENT_GUESTBOOK",
                "发表留言太频繁，请稍后再试",
                Some(30),
            ),
            Self::Limit(n) => (
                Status::TOO_MANY_REQUESTS,
                "RATE_LIMIT_EXCEEDED",
                "请求太频繁，请稍后再试",
                Some(n),
            ),
        };
        let mut body = json!({"success":false,"error_code":code,"message":message});
        if let Some(n) = delay {
            body["retry_after"] = json!(n);
            return (
                status,
                [(header::RETRY_AFTER, HeaderValue::from(n))],
                Json(body),
            )
                .into_response();
        }
        (status, Json(body)).into_response()
    }
}

fn entry_id(raw: &str) -> Outcome<i64> {
    Ok(activities::number(raw, "path.entry_id")?)
}

fn projection(row: Entry) -> Value {
    // Never resolve remote avatars or derive their URLs from private identifiers.
    let mut data = json!(row);
    data["author_avatar"] = json!("");
    for key in ["resolved_avatar_url", "qq", "github", "title"] {
        data[key] = Value::Null;
    }
    data
}

fn require_staff(user: Option<&User>) -> Outcome<&User> {
    let user = user.ok_or(Failure::Unauthorized)?;
    if !user.role.staff() {
        return Err(Failure::Denied.into());
    }
    Ok(user)
}

async fn listing(s: &Service, h: &HeaderMap, q: &Params, admin: bool) -> Outcome<Json<Value>> {
    let user = viewer(s, h).await?;
    if admin {
        require_staff(user.as_ref())?;
    }
    let (page, size) = window(q, 12)?;
    let filter = Filter {
        status: q
            .get("status")
            .map(String::as_str)
            .or((!admin).then_some("approved")),
        include_trashed: !admin && q.get("include").is_some_and(|v| v == "trashed"),
        keyword: q.get("keyword").filter(|_| admin).map(String::as_str),
    };
    if filter.keyword.is_some_and(|v| v.contains('\0'))
        || filter.status.is_some_and(|v| v.contains('\0'))
    {
        return Err(Issue::field("filter").into());
    }
    let (rows, total) =
        s.db.guestbook(user.as_ref(), filter, size, (page - 1) * size)
            .await?;
    Ok(activities::paged(
        rows.into_iter().map(projection).collect::<Vec<_>>(),
        total,
        page,
        size,
    ))
}

async fn list(State(s): State<App>, h: HeaderMap, Query(q): Query<Params>) -> Outcome<Json<Value>> {
    listing(&s, &h, &q, false).await
}

async fn admin(
    State(s): State<App>,
    h: HeaderMap,
    Query(q): Query<Params>,
) -> Outcome<Json<Value>> {
    listing(&s, &h, &q, true).await
}

async fn publish(
    State(s): State<App>,
    h: HeaderMap,
    peer: Peer,
    body: Payload<Input>,
) -> Outcome<Response> {
    let ip = address(peer);
    s.guestbook_limits.post(ip).await?;
    let Json(input) = body.map_err(|_| Issue::field("body"))?;
    let row = submission::save(&s, &h, ip, input).await?;
    Ok((Status::CREATED, Json(projection(row))).into_response())
}

async fn increment(s: &Service, ip: IpAddr, id: i64) -> Outcome<i64> {
    s.guestbook_limits.like(ip).await?;
    s.db.like_guestbook(id).await?.ok_or(Error::Missing)
}

async fn like(State(s): State<App>, peer: Peer, Path(raw): Path<String>) -> Outcome<Json<Value>> {
    let count = increment(&s, address(peer), entry_id(&raw)?).await?;
    Ok(Json(json!({"success":true,"likes_count":count})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    ids: Vec<i64>,
    action: Action,
}

async fn moderate(
    s: &Service,
    h: &HeaderMap,
    actor: Staff,
    op: Batch,
    single: bool,
) -> Outcome<Moderated> {
    if !(1..=500).contains(&op.ids.len()) {
        return Err(Issue::field("ids").into());
    }
    let _guard = s.active_staff_lock(actor, h).await?;
    let current = s.current(h).await?;
    let result =
        s.db.moderate_guestbook(&current, &op.ids, op.action, single)
            .await?;
    if single && result.processed == 0 {
        return Err(Error::Missing);
    }
    Ok(result)
}

async fn batch(
    State(s): State<App>,
    h: HeaderMap,
    actor: std::result::Result<Staff, Failure>,
    body: Payload<Batch>,
) -> Outcome<Json<Value>> {
    let actor = actor?;
    let Json(op) = body.map_err(|_| Issue::field("body"))?;
    let result = moderate(&s, &h, actor, op, false).await?;
    Ok(Json(
        json!({"success":true,"message":format!("已处理 {} 条",result.processed)}),
    ))
}

async fn single(
    State(s): State<App>,
    h: HeaderMap,
    actor: std::result::Result<Staff, Failure>,
    Extension(action): Extension<Action>,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    let actor = actor?;
    let op = Batch {
        ids: vec![entry_id(&raw)?],
        action,
    };
    let result = moderate(&s, &h, actor, op, true).await?;
    Ok(Json(match result.entry {
        Some(row) => projection(row),
        None => json!({"success":true,"message":"留言已删除"}),
    }))
}
