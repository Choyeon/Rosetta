//! Staff-only webhook configuration and a strictly offline delivery simulator.
use super::*;
use activities::{Body, Params, body, number, window};
use announcements::{Issue, Outcome, now};
use rosetta_database::webhooks::{Attempt, Changes, Dispatch, Endpoint, Receipt, Save};
use serde_json::Value;
use sha2::{Digest, Sha256};

mod pages;
mod simulator;
pub(super) use pages::routes;
pub(super) use simulator::Queue;

const MISSING: &str = "Webhook 不存在";
const URL_ERROR: &str = "请使用不含凭据、查询串或片段的 HTTP(S) 示例地址";
const EVENTS: &[(&str, &str)] = &[
    ("post.created", "文章创建"),
    ("post.updated", "文章更新"),
    ("post.published", "文章发布"),
    ("post.deleted", "文章删除"),
    ("comment.created", "评论创建"),
    ("comment.deleted", "评论删除"),
    ("user.registered", "用户注册"),
    ("media.uploaded", "媒体上传"),
    ("media.updated", "媒体更新"),
    ("media.deleted", "媒体删除"),
    ("album.created", "相册创建"),
    ("album.updated", "相册更新"),
    ("album.deleted", "相册删除"),
    ("photo.created", "照片创建"),
    ("photo.updated", "照片更新"),
    ("photo.deleted", "照片删除"),
    ("announcement.created", "公告创建"),
    ("announcement.updated", "公告更新"),
    ("announcement.deleted", "公告删除"),
];

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/webhooks", get(list).post(create))
        .route("/api/webhooks/events", get(events))
        .route("/api/webhooks/{webhook_id}", put(update).delete(remove))
        .route("/api/webhooks/{webhook_id}/deliveries", get(history))
        .route("/api/webhooks/{webhook_id}/test", post(test))
        .route("/api/webhooks/{webhook_id}/regenerate-secret", post(rotate))
        .route("/api/webhooks/deliveries/{delivery_id}/retry", post(retry))
}

async fn events() -> Json<Value> {
    Json(
        json!({"events": EVENTS.iter().map(|(name,description)|json!({"type":name,"description":description})).collect::<Vec<_>>()}),
    )
}

fn paged((items, total): (impl Serialize, i64), page: i64, size: i64) -> Json<Value> {
    Json(json!({"items":items,"total":total,"page":page,"page_size":size}))
}

fn key(raw: &str) -> Outcome<i64> {
    number(raw, "path.webhook_id")
}

async fn list(
    State(s): State<App>,
    actor: Result<Staff>,
    Query(q): Query<Params>,
) -> Outcome<Json<Value>> {
    actor?;
    let (page, size) = window(&q, 20)?;
    Ok(paged(
        s.db.webhooks(size, (page - 1) * size).await?,
        page,
        size,
    ))
}

async fn history(
    State(s): State<App>,
    actor: Result<Staff>,
    Path(raw): Path<String>,
    Query(q): Query<Params>,
) -> Outcome<Json<Value>> {
    actor?;
    let (page, size) = window(&q, 20)?;
    let rows =
        s.db.webhook_deliveries(key(&raw)?, size, (page - 1) * size)
            .await?
            .ok_or(Issue::Missing(MISSING))?;
    Ok(paged(rows, page, size))
}

fn digest(secret: &str) -> String {
    if secret.is_empty() {
        String::new()
    } else {
        format!("{:x}", Sha256::digest(secret.as_bytes()))
    }
}

fn changes(input: Value, create: bool) -> Outcome<Changes> {
    let obj = input
        .as_object()
        .ok_or_else(|| Issue::Field("body".into()))?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "url" | "name" | "secret" | "events" | "provider" | "active"
        )
    }) {
        return Err(Issue::Field("body".into()));
    }
    let text = |field: &str, min: usize, max: usize, required: bool| -> Outcome<Option<String>> {
        match obj.get(field) {
            None if !required => Ok(None),
            Some(Value::Null) if !create || field == "secret" => Ok(None),
            Some(Value::String(v))
                if (min..=max).contains(&v.chars().count()) && !v.contains('\0') =>
            {
                Ok(Some(v.clone()))
            }
            _ => Err(Issue::field(field)),
        }
    };
    let name = text("name", 1, 100, create)?;
    if let Some(name) = &name {
        announcements::plain("name", name, 100)?;
    }
    let url = text("url", 8, 500, create)?;
    if url
        .as_deref()
        .is_some_and(|v| simulator::target(v).is_none())
    {
        return Err(Issue::Invalid(URL_ERROR));
    }
    let provider = text("provider", 1, 10, false)?;
    if provider
        .as_ref()
        .is_some_and(|v| !rosetta_web::webhooks::PROVIDERS.contains(&v.as_str()))
    {
        return Err(Issue::field("provider"));
    }
    let events = match obj.get("events") {
        None | Some(Value::Null) if !create => None,
        Some(Value::Array(items)) if !items.is_empty() => {
            let mut names = Vec::new();
            for item in items {
                let name = item
                    .as_str()
                    .filter(|v| EVENTS.iter().any(|(k, _)| k == v))
                    .ok_or_else(|| Issue::field("events"))?;
                if !names.iter().any(|n| n == name) {
                    names.push(name.to_owned());
                }
            }
            Some(names)
        }
        _ => return Err(Issue::field("events")),
    };
    let active = match obj.get("active") {
        None => None,
        Some(Value::Null) if !create => None,
        Some(Value::Bool(v)) => Some(*v),
        _ => return Err(Issue::field("active")),
    };
    let secret_digest = text("secret", 0, 100, false)?.map(|v| digest(&v));
    Ok(Changes {
        name,
        url,
        provider,
        events,
        active,
        secret_digest,
    })
}

// Fixed action names and numeric identifiers only. Never log request values.
fn audit(actor: Staff, action: &'static str, endpoint: i64, success: bool) {
    tracing::info!(target:"webhooks",actor=actor.id,action,endpoint,success,simulation=true);
}

async fn save(s: &Service, actor: Staff, id: Option<i64>, input: Value) -> Outcome<Endpoint> {
    let fields = changes(input, id.is_none())?;
    let op = id.map_or(Save::Create { actor: actor.id }, Save::Update);
    let row =
        s.db.save_webhook(op, fields, &now()?)
            .await?
            .ok_or(Issue::Missing(MISSING))?;
    audit(
        actor,
        if id.is_some() { "update" } else { "create" },
        row.id,
        true,
    );
    Ok(row)
}

async fn persist(
    s: &Service,
    actor: Staff,
    h: &HeaderMap,
    raw: Option<&str>,
    input: Body,
) -> Outcome<Response> {
    let _guard = s.active_staff_lock(actor, h).await?;
    match save(s, actor, raw.map(key).transpose()?, body(input)?).await {
        Ok(row) => Ok(Json(row).into_response()),
        Err(Issue::Invalid(message)) => Ok((
            Status::BAD_REQUEST,
            Json(json!({"success":false,"error_code":"BAD_REQUEST","message":message})),
        )
            .into_response()),
        Err(err) => Err(err),
    }
}

async fn create(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    input: Body,
) -> Outcome<Response> {
    persist(&s, actor?, &h, None, input).await
}
async fn update(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
    input: Body,
) -> Outcome<Response> {
    persist(&s, actor?, &h, Some(&raw), input).await
}

async fn delete(s: &Service, actor: Staff, id: i64) -> Outcome<()> {
    if !s.db.delete_webhook(id).await? {
        return Err(Issue::Missing(MISSING));
    }
    audit(actor, "delete", id, true);
    Ok(())
}
async fn remove(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    let actor = actor?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    delete(&s, actor, key(&raw)?).await?;
    Ok(Json(json!({"success":true,"message":"Webhook 已删除"})))
}

async fn regenerate(s: &Service, actor: Staff, id: i64) -> Outcome<String> {
    let secret = format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    );
    let fields = Changes {
        secret_digest: Some(digest(&secret)),
        ..Default::default()
    };
    s.db.save_webhook(Save::Update(id), fields, &now()?)
        .await?
        .ok_or(Issue::Missing(MISSING))?;
    audit(actor, "regenerate-secret", id, true);
    Ok(secret)
}
async fn rotate(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    let actor = actor?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    let secret = regenerate(&s, actor, key(&raw)?).await?;
    Ok(Json(
        json!({"success":true,"message":"模拟密钥已重新生成，仅显示一次","data":{"secret":secret}}),
    ))
}

fn synthetic(id: i64, event: &str) -> Outcome<Dispatch> {
    let payload =
        json!({"event":event,"timestamp":now()?,"data":{"message":"This is a test webhook"}})
            .to_string();
    Ok(Dispatch::New {
        endpoint: id,
        event: event.into(),
        payload,
    })
}

async fn dispatch(s: &Service, actor: Staff, op: Dispatch) -> Outcome<Receipt> {
    let retry = matches!(op, Dispatch::Retry(_));
    let mut queue = s.webhook_queue.lock().await;
    match s
        .db
        .simulate_webhook(op, &now()?, |ep, event, bytes| {
            queue.simulate(ep, event, bytes)
        })
        .await?
    {
        Attempt::Missing => Err(Issue::Missing(if retry {
            "投递记录不存在"
        } else {
            MISSING
        })),
        Attempt::Skipped => Err(Issue::field("events")),
        Attempt::Recorded { endpoint, receipt } => {
            audit(
                actor,
                if retry { "retry" } else { "simulate" },
                endpoint,
                receipt.error.is_none(),
            );
            Ok(receipt)
        }
    }
}
async fn test(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    let actor = actor?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    let r = dispatch(&s, actor, synthetic(key(&raw)?, "test")?).await?;
    Ok(Json(
        json!({"success":r.error.is_none(),"status_code":r.status_code,
        "message":if r.error.is_none(){"模拟测试成功"}else{"模拟测试失败"}}),
    ))
}
async fn retry(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    let actor = actor?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    let r = dispatch(
        &s,
        actor,
        Dispatch::Retry(number(&raw, "path.delivery_id")?),
    )
    .await?;
    Ok(Json(
        json!({"success":r.error.is_none(),"message":if r.error.is_none(){"模拟重试成功"}else{"模拟重试失败"}}),
    ))
}
