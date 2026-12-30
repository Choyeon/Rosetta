//! Announcement endpoints and the common write path for scheduled homepage content.
use super::*;
use axum::extract::rejection::JsonRejection;
use rosetta_database::announcements::{Announcement, Audience, Channel, Entry};
use serde_json::{Map, Value};
use time::{
    OffsetDateTime, PrimitiveDateTime, UtcOffset, format_description::well_known::Rfc3339,
    macros::format_description,
};

mod page;
pub(super) use page::{panel, routes};

pub(super) fn api() -> Router<App> {
    management::<Announcement>(
        "/api/admin/announcements",
        "/api/admin/announcements/{announcement_id}",
        "/api/admin/announcements/{announcement_id}/toggle",
    )
    .route("/api/announcements", get(active))
}

async fn active(State(s): State<App>) -> Result<Json<Vec<Entry<Announcement>>>> {
    Ok(Json(s.db.entries(Audience::Public(&now()?)).await?))
}

pub(super) trait Managed: Channel + Send + Sync + 'static {
    const PARAM: &'static str;
    const MISSING: &'static str;
    const DELETED: &'static str;
    fn validate(&self, creating: bool) -> Outcome<()>;
}

impl Managed for Announcement {
    const PARAM: &'static str = "path.announcement_id";
    const MISSING: &'static str = "公告不存在";
    const DELETED: &'static str = "公告已删除";

    fn validate(&self, _: bool) -> Outcome<()> {
        plain("title", &self.title, 200)?;
        plain("content", &self.content, 2000)?;
        if !matches!(self.kind.as_str(), "info" | "warning" | "success" | "error") {
            return Err(Issue::field("type"));
        }
        Ok(())
    }
}

pub(super) fn plain(field: &str, text: &str, max: usize) -> Outcome<()> {
    if text.trim().is_empty() || text.contains(['<', '>', '\0']) || text.chars().count() > max {
        return Err(Issue::field(field));
    }
    Ok(())
}

pub(super) fn management<T: Managed>(base: &str, item: &str, toggle_path: &str) -> Router<App> {
    Router::new()
        .route(base, get(list::<T>).post(create::<T>))
        .route(item, put(update::<T>).delete(remove::<T>))
        .route(toggle_path, put(toggle::<T>))
}

pub(super) type Outcome<T> = std::result::Result<T, Issue>;
type Payload = Map<String, Value>;
type Body = std::result::Result<Json<Payload>, JsonRejection>;

#[derive(Debug)]
pub(super) enum Issue {
    Field(String),
    Invalid(&'static str),
    Missing(&'static str),
    Conflict,
    Service(Failure),
}

impl Issue {
    pub(super) fn field(name: &str) -> Self {
        Self::Field(format!("body.{name}"))
    }
}

impl From<Failure> for Issue {
    fn from(value: Failure) -> Self {
        Self::Service(value)
    }
}

impl From<anyhow::Error> for Issue {
    fn from(value: anyhow::Error) -> Self {
        Self::Service(value.into())
    }
}

impl IntoResponse for Issue {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Field(field) => {
                return legacy_read::error(
                    Failure::Invalid,
                    Lang::Zh,
                    vec![json!({"field":field,"message":"字段值无效","type":"value_error"})],
                );
            }
            Self::Invalid(text) => (Status::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR", text),
            Self::Missing(text) => (Status::NOT_FOUND, "NOT_FOUND", text),
            Self::Conflict => (Status::CONFLICT, "CONFLICT", "内容已变更，请刷新后重试"),
            Self::Service(Failure::Denied) => (Status::FORBIDDEN, "FORBIDDEN", "需要管理员权限"),
            Self::Service(Failure::Unauthorized) => {
                (Status::UNAUTHORIZED, "UNAUTHORIZED", "请先登录")
            }
            Self::Service(e) => return e.into_response(),
        };
        (
            status,
            Json(json!({"success":false,"error_code":code,"message":message})),
        )
            .into_response()
    }
}

fn timestamp(time: OffsetDateTime) -> Option<String> {
    let utc = time.checked_to_offset(UtcOffset::UTC)?;
    if !(1..=9999).contains(&utc.year()) {
        return None;
    }
    utc.format(format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:6]Z"
    ))
    .ok()
}

pub(super) fn now() -> Result<String> {
    timestamp(OffsetDateTime::now_utc()).ok_or(Failure::Internal)
}

fn normalize(value: &str) -> Option<String> {
    let instant = OffsetDateTime::parse(value, &Rfc3339).or_else(|_| {
        PrimitiveDateTime::parse(value, format_description!("[year]-[month]-[day]T[hour]:[minute][optional [:[second][optional [.[subsecond]]]]]"))
            .map(PrimitiveDateTime::assume_utc)
    }).ok()?;
    timestamp(instant)
}

fn apply<T: Managed>(entry: Entry<T>, patch: Payload) -> Outcome<Entry<T>> {
    let mut data = serde_json::to_value(&entry).map_err(|_| Failure::Internal)?;
    let fields = data.as_object_mut().ok_or(Failure::Internal)?;
    let both = patch.contains_key("start_time") && patch.contains_key("end_time");
    for (key, value) in patch {
        if matches!(key.as_str(), "id" | "created_at" | "updated_at") || !fields.contains_key(&key)
        {
            return Err(Issue::field(&key));
        }
        let value = match key.as_str() {
            "start_time" | "end_time" if !value.is_null() => Value::String(
                value
                    .as_str()
                    .and_then(normalize)
                    .ok_or_else(|| Issue::field(&key))?,
            ),
            "sort_order" | "overlay_opacity" if value.as_i64().is_none() => {
                return Err(Issue::field(&key));
            }
            "is_dismissible" | "is_active" if !value.is_boolean() => {
                return Err(Issue::field(&key));
            }
            _ => value,
        };
        fields.insert(key, value);
    }
    let mut merged: Entry<T> =
        serde_json::from_value(data).map_err(|_| Issue::Field("body".into()))?;
    merged.revision = entry.revision;
    if merged.sort_order < 0 {
        return Err(Issue::field("sort_order"));
    }
    if let (Some(start), Some(end)) = (&merged.start_time, &merged.end_time)
        && start >= end
    {
        return Err(if T::KEY == Announcement::KEY && both {
            Issue::Field("body".into())
        } else {
            Issue::Invalid("结束时间必须晚于开始时间")
        });
    }
    merged.fields.validate(entry.id == 0)?;
    Ok(merged)
}

enum Edit {
    Save(Option<i64>, Payload),
    Toggle(i64),
}

async fn edit<T: Managed>(
    s: &Service,
    staff: Staff,
    headers: &HeaderMap,
    action: Edit,
) -> Outcome<Entry<T>> {
    let _guard = s.active_staff_lock(staff, headers).await?;
    let instant = now()?;
    let prior = match &action {
        Edit::Save(None, _) => Entry::<T>::new(&instant),
        Edit::Save(Some(id), _) | Edit::Toggle(id) => {
            s.db.entry(*id).await?.ok_or(Issue::Missing(T::MISSING))?
        }
    };
    let mut row = match action {
        Edit::Save(_, fields) => apply(prior, fields)?,
        Edit::Toggle(_) => Entry {
            is_active: !prior.is_active,
            ..prior
        },
    };
    row.updated_at = instant;
    s.db.save_entry(&row).await?.ok_or(Issue::Conflict)
}

async fn delete<T: Managed>(
    s: &Service,
    staff: Staff,
    headers: &HeaderMap,
    id: i64,
) -> Outcome<()> {
    let _guard = s.active_staff_lock(staff, headers).await?;
    if !s.db.delete_entry::<T>(id).await? {
        return Err(Issue::Missing(T::MISSING));
    }
    Ok(())
}

fn id<T: Managed>(raw: &str) -> Outcome<i64> {
    legacy_read::integer(raw).ok_or_else(|| Issue::Field(T::PARAM.into()))
}

fn boolean(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" | "y" | "t" => Some(true),
        "0" | "false" | "off" | "no" | "n" | "f" => Some(false),
        _ => None,
    }
}

fn payload(input: Body) -> Outcome<Payload> {
    input
        .map(|Json(map)| map)
        .map_err(|_| Issue::Field("body".into()))
}

async fn list<T: Managed>(
    State(s): State<App>,
    actor: Result<Staff>,
    Query(q): Query<Vec<(String, String)>>,
) -> Outcome<Json<Vec<Entry<T>>>> {
    actor?;
    let filter = q
        .iter()
        .rev()
        .find(|(k, _)| k == "is_active")
        .map(|(_, v)| boolean(v).ok_or_else(|| Issue::Field("query.is_active".into())))
        .transpose()?;
    Ok(Json(s.db.entries(Audience::Staff(filter)).await?))
}

async fn create<T: Managed>(
    State(s): State<App>,
    actor: Result<Staff>,
    headers: HeaderMap,
    input: Body,
) -> Outcome<(Status, Json<Entry<T>>)> {
    let row = edit(&s, actor?, &headers, Edit::Save(None, payload(input)?)).await?;
    Ok((Status::CREATED, Json(row)))
}

async fn update<T: Managed>(
    State(s): State<App>,
    actor: Result<Staff>,
    headers: HeaderMap,
    Path(raw): Path<String>,
    input: Body,
) -> Outcome<Json<Entry<T>>> {
    Ok(Json(
        edit(
            &s,
            actor?,
            &headers,
            Edit::Save(Some(id::<T>(&raw)?), payload(input)?),
        )
        .await?,
    ))
}

async fn toggle<T: Managed>(
    State(s): State<App>,
    actor: Result<Staff>,
    headers: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Entry<T>>> {
    Ok(Json(
        edit(&s, actor?, &headers, Edit::Toggle(id::<T>(&raw)?)).await?,
    ))
}

async fn remove<T: Managed>(
    State(s): State<App>,
    actor: Result<Staff>,
    headers: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    delete::<T>(&s, actor?, &headers, id::<T>(&raw)?).await?;
    Ok(Json(json!({"success":true,"message":T::DELETED})))
}
