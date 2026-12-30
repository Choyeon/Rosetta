//! Bounded instance-local audit events. Never copy requests, identities, IPs or headers.
//! Only explicit tool mutations append synthetic rows. Reading and exporting are pure.
use super::*;
use axum::{extract::rejection::QueryRejection, routing::delete};
use rosetta_web::audit_logs::{PATH, Report, Row};
use serde_json::Value;
use std::collections::VecDeque;
use time::{
    Date, Duration as Span, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339,
    macros::format_description,
};
use url::form_urlencoded::Serializer;

const CAPACITY: usize = 10_000;
#[cfg(test)]
mod tests;
const EXPORT_LIMIT: usize = 1_000;
const EXPORT: &str = "/api/admin/logs/export";
type Params<T> = std::result::Result<Query<T>, QueryRejection>;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/admin/logs", get(list))
        .route(EXPORT, get(export))
        .route("/api/admin/logs/retention", delete(retention))
}

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new().route(&l.path(PATH), get(page).post(cleanup_form))
}

#[derive(Clone, Serialize)]
struct Actor {
    id: i64,
    username: String,
    nickname: Option<String>,
    avatar: Option<String>,
    resolved_avatar_url: Option<String>,
}

#[derive(Clone, Serialize)]
struct Entry {
    id: u64,
    user: Option<Actor>,
    action: &'static str,
    resource_type: &'static str,
    resource_id: Option<i64>,
    detail: Value,
    ip_address: Option<String>,
    user_agent: Option<String>,
    request_path: &'static str,
    request_method: &'static str,
    status: &'static str,
    error_code: Option<&'static str>,
    created_at: String,
    #[serde(skip)]
    at: OffsetDateTime,
}

pub(super) enum Event {
    Flush(usize),
    Upgrade,
    Retention {
        days: i64,
        deleted: usize,
        before: String,
    },
}

#[derive(Default)]
pub(super) struct Store {
    sequence: u64,
    rows: VecDeque<Entry>,
}

fn iso(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).expect("internal UTC timestamp")
}

impl Store {
    pub(super) fn record(&mut self, id: i64, event: Event) {
        self.append(id, event, OffsetDateTime::now_utc());
    }

    fn append(&mut self, id: i64, event: Event, at: OffsetDateTime) {
        let (action, resource_type, path, detail) = match event {
            Event::Flush(n) => (
                "flush",
                "cache",
                "/api/admin/cache/flush",
                json!({"deleted_keys":n}),
            ),
            Event::Upgrade => (
                "upgrade",
                "alembic",
                "/api/admin/alembic/upgrade",
                json!({"simulation":true}),
            ),
            Event::Retention {
                days,
                deleted,
                before,
            } => (
                "delete",
                "logs",
                "/api/admin/logs/retention",
                json!({"days":days,"deleted_count":deleted,"cutoff":before}),
            ),
        };
        self.sequence += 1;
        if self.rows.len() == CAPACITY {
            self.rows.pop_front();
        }
        self.rows.push_back(Entry {
            id: self.sequence,
            user: Some(Actor {
                id,
                username: format!("staff-{id}"),
                nickname: None,
                avatar: None,
                resolved_avatar_url: None,
            }),
            action,
            resource_type,
            resource_id: None,
            detail,
            ip_address: None,
            user_agent: None,
            request_path: path,
            request_method: if resource_type == "logs" {
                "DELETE"
            } else {
                "POST"
            },
            status: "success",
            error_code: None,
            created_at: iso(at),
            at,
        });
    }

    fn prune(&mut self, id: i64, days: i64, now: OffsetDateTime) -> Cleanup {
        let cutoff = now - Span::days(days);
        let before = iso(cutoff);
        let n = self.rows.len();
        self.rows.retain(|r| r.at >= cutoff);
        let deleted_count = n - self.rows.len();
        self.append(
            id,
            Event::Retention {
                days,
                deleted: deleted_count,
                before: before.clone(),
            },
            now,
        );
        Cleanup {
            deleted_count,
            before,
        }
    }

    fn select(&self, f: &Filter, offset: usize, limit: usize) -> (usize, Vec<Entry>) {
        let mut matches: Vec<_> = self.rows.iter().filter(|r| f.accept(r)).collect();
        matches.sort_unstable_by_key(|r| std::cmp::Reverse((r.at, r.id)));
        let count = matches.len();
        (
            count,
            matches
                .into_iter()
                .skip(offset)
                .take(limit)
                .cloned()
                .collect(),
        )
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Input {
    page: Option<String>,
    page_size: Option<String>,
    format: String,
    action: String,
    resource_type: String,
    status: Option<String>,
    user_id: String,
    q: String,
    from: String,
    to: String,
}

struct Filter {
    user: Option<i64>,
    from: Option<OffsetDateTime>,
    to: Option<OffsetDateTime>,
    needle: String,
    input: Input,
}

fn date(raw: &str, end: bool) -> Option<OffsetDateTime> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let d = Date::parse(raw, format_description!("[year]-[month]-[day]"))
        .ok()
        .map(|d| d.midnight().assume_utc())
        .or_else(|| OffsetDateTime::parse(raw, &Rfc3339).ok())
        .or_else(|| OffsetDateTime::parse(&format!("{raw}Z"), &Rfc3339).ok());
    let Some(d) = d else {
        tracing::warn!("Ignored invalid audit date filter");
        return None;
    };
    let d = d.to_offset(UtcOffset::UTC);
    if end && d.time().as_hms() == (0, 0, 0) {
        d.date()
            .next_day()
            .map(|next| next.midnight().assume_utc() - Span::NANOSECOND)
            .or(Some(d))
    } else {
        Some(d)
    }
}

impl Filter {
    fn parse(input: Input) -> Result<Self> {
        if !matches!(input.status.as_deref(), None | Some("success" | "failed")) {
            return Err(Failure::Invalid);
        }
        let user = if input.user_id.is_empty() {
            None
        } else {
            Some(input.user_id.parse::<i64>().map_err(|_| Failure::Invalid)?).filter(|v| *v != 0)
        };
        Ok(Self {
            user,
            from: date(&input.from, false),
            to: date(&input.to, true),
            needle: input.q.to_lowercase(),
            input,
        })
    }

    fn accept(&self, r: &Entry) -> bool {
        let i = &self.input;
        let contains = |s: &str| s.to_lowercase().contains(&self.needle);
        self.user
            .is_none_or(|id| r.user.as_ref().is_some_and(|u| u.id == id))
            && (i.action.is_empty() || i.action == r.action)
            && (i.resource_type.is_empty() || i.resource_type == r.resource_type)
            && i.status.as_deref().is_none_or(|s| s == r.status)
            && self.from.is_none_or(|d| r.at >= d)
            && self.to.is_none_or(|d| r.at <= d)
            && (self.needle.is_empty()
                || r.error_code.is_some_and(contains)
                || r.ip_address.as_deref().is_some_and(contains)
                || contains(&r.detail.to_string()))
    }
}

fn positive(raw: &Option<String>, fallback: usize) -> Result<usize> {
    raw.as_deref().map_or(Ok(fallback), |v| {
        v.parse().ok().filter(|n| *n > 0).ok_or(Failure::Invalid)
    })
}

#[derive(Serialize)]
struct Listing {
    items: Vec<Entry>,
    total: usize,
    page: usize,
    page_size: usize,
    total_pages: usize,
}

async fn listing(s: &Service, f: &Filter, default_size: usize) -> Result<Listing> {
    let page = positive(&f.input.page, 1)?;
    let page_size = positive(&f.input.page_size, default_size)?;
    if page_size > 200 {
        return Err(Failure::Invalid);
    }
    let (total, items) =
        s.audit
            .lock()
            .await
            .select(f, (page - 1).saturating_mul(page_size), page_size);
    Ok(Listing {
        items,
        total,
        page,
        page_size,
        total_pages: total.div_ceil(page_size),
    })
}

async fn list(State(s): State<App>, _: Staff, params: Params<Input>) -> Result<Json<Listing>> {
    let f = Filter::parse(params.map_err(|_| Failure::Invalid)?.0)?;
    Ok(Json(listing(&s, &f, 50).await?))
}

fn csv_cell(text: &str) -> String {
    let mut s = String::new();
    if text.trim_start().starts_with(['=', '+', '-', '@']) {
        s.push('\t');
    }
    s.push_str(text);
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

fn csv(rows: &[Entry]) -> String {
    let mut out =
        String::from("ID,用户,操作,资源类型,资源ID,详情,IP地址,状态,错误码,请求,创建时间\r\n");
    for r in rows {
        let fields = [
            r.id.to_string(),
            r.user
                .as_ref()
                .map(|u| u.username.clone())
                .unwrap_or_default(),
            r.action.into(),
            r.resource_type.into(),
            r.resource_id.map(|id| id.to_string()).unwrap_or_default(),
            match &r.detail {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            },
            r.ip_address.clone().unwrap_or_default(),
            r.status.into(),
            r.error_code.unwrap_or_default().into(),
            format!("{} {}", r.request_method, r.request_path)
                .trim()
                .into(),
            r.created_at.clone(),
        ];
        out.push_str(
            &fields
                .iter()
                .map(|v| csv_cell(v))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push_str("\r\n");
    }
    out
}

async fn export(State(s): State<App>, _: Staff, params: Params<Input>) -> Result<Response> {
    let f = Filter::parse(params.map_err(|_| Failure::Invalid)?.0)?;
    let (_, items) = s.audit.lock().await.select(&f, 0, EXPORT_LIMIT);
    let (mime, name, content) = if f.input.format == "csv" {
        (
            "text/csv; charset=utf-8",
            "attachment; filename=operation_logs.csv",
            csv(&items),
        )
    } else {
        (
            "application/json",
            "attachment; filename=operation_logs.json",
            serde_json::to_string_pretty(&items).map_err(|_| Failure::Internal)?,
        )
    };
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_DISPOSITION, name),
        ],
        content,
    )
        .into_response())
}

#[derive(Deserialize)]
struct Days {
    days: Option<i64>,
}
#[derive(Serialize)]
struct Cleanup {
    deleted_count: usize,
    before: String,
}
async fn clean(s: &Service, actor: Staff, headers: &HeaderMap, days: i64) -> Result<Cleanup> {
    if !(1..=3650).contains(&days) {
        return Err(Failure::Invalid);
    }
    let _guard = s.active_staff_lock(actor, headers).await?;
    Ok(s.audit
        .lock()
        .await
        .prune(actor.id, days, OffsetDateTime::now_utc()))
}

async fn retention(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    params: Params<Days>,
) -> Result<Json<Cleanup>> {
    let days = params.map_err(|_| Failure::Invalid)?.0.days.unwrap_or(7);
    Ok(Json(clean(&s, actor, &headers, days).await?))
}

fn report(l: Lang, i: &Input, data: Listing) -> Report {
    let status = i.status.as_deref().unwrap_or_default();
    let fields = [
        ("action", i.action.as_str()),
        ("status", status),
        ("resource_type", &i.resource_type),
        ("user_id", &i.user_id),
        ("q", &i.q),
        ("from", &i.from),
        ("to", &i.to),
    ];
    let qs = Serializer::new(String::new())
        .extend_pairs(fields.into_iter().filter(|(_, v)| !v.is_empty()))
        .finish();
    let url = |page| {
        format!(
            "{}?page={page}&page_size={}&{qs}",
            l.path(PATH),
            data.page_size
        )
    };
    let rows = data
        .items
        .into_iter()
        .map(|r| Row {
            id: r.id,
            actor: r.user.map_or_else(|| "—".to_string(), |u| u.username),
            action: r.action,
            resource: r.resource_type,
            created_at: r.created_at,
            status: r.status,
            detail: format!(
                "{} {}\n{}\n{} {}",
                r.request_method,
                r.request_path,
                r.detail,
                r.ip_address.unwrap_or_default(),
                r.error_code.unwrap_or_default()
            ),
        })
        .collect();
    Report {
        rows,
        total: data.total,
        page: data.page,
        pages: data.total_pages,
        size: data.page_size,
        prev: (data.page > 1).then(|| url(data.page - 1)),
        next: (data.page < data.total_pages).then(|| url(data.page + 1)),
        csv: format!("{EXPORT}?format=csv&{qs}"),
        json: format!("{EXPORT}?format=json&{qs}"),
        user: i.user_id.clone(),
        action: i.action.clone(),
        resource: i.resource_type.clone(),
        status: status.into(),
        q: i.q.clone(),
        from: i.from.clone(),
        to: i.to.clone(),
    }
}

async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    params: Params<Input>,
) -> Result<Html<String>> {
    let mut input = params.map_err(|_| Failure::Invalid)?.0;
    if input.status.as_deref() == Some("") {
        input.status = None;
    }
    let f = Filter::parse(input)?;
    if matches!((f.from,f.to),(Some(a),Some(b)) if a>b) {
        return Err(Failure::Invalid);
    }
    let data = listing(&s, &f, 15).await?;
    Ok(Html(s.page(l).audit_logs(&report(l, &f.input, data), None)))
}

#[derive(Deserialize)]
struct CleanForm {
    days: i64,
    confirm: Option<String>,
}
async fn cleanup_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    headers: HeaderMap,
    Form(input): Form<CleanForm>,
) -> Result<Html<String>> {
    if input.confirm.as_deref() != Some("清理日志") {
        return Err(Failure::Invalid);
    }
    let deleted = clean(&s, actor, &headers, input.days).await?;
    let f = Filter::parse(Input::default())?;
    let data = listing(&s, &f, 15).await?;
    Ok(Html(s.page(l).audit_logs(
        &report(l, &f.input, data),
        Some(deleted.deleted_count),
    )))
}
