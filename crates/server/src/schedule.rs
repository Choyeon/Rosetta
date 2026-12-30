//! Timed releases of approved, private drafts. The worker and the two
//! staff queue views use the same clock, write path and invalidation.

use super::*;
use articles::{PAGE_SIZE, Pagination, offset};
use rosetta_database::ScheduledDraft;
use time::{
    OffsetDateTime, PrimitiveDateTime, UtcOffset, format_description::well_known::Rfc3339,
    macros::format_description,
};

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path("/admin/scheduled"), get(index))
        .route(&l.path("/admin/drafts/{slug}/schedule"), post(submit))
}

pub(super) fn api() -> Router<App> {
    Router::new().route("/api/v1/scheduled", get(list)).route(
        "/api/v1/drafts/{slug}/schedule",
        axum::routing::put(set).delete(cancel),
    )
}

fn utc(value: OffsetDateTime) -> Result<String> {
    let value = value
        .checked_to_offset(UtcOffset::UTC)
        .ok_or(Failure::InvalidSchedule)?;
    if !(1..=9999).contains(&value.year()) {
        return Err(Failure::InvalidSchedule);
    }
    value
        .format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]Z"
        ))
        .map_err(|_| Failure::InvalidSchedule)
}

fn parse(value: &str) -> Result<OffsetDateTime> {
    // datetime-local sends neither a zone nor seconds when seconds are zero.
    OffsetDateTime::parse(value, &Rfc3339).or_else(|_| {
        PrimitiveDateTime::parse(value, format_description!("[year]-[month]-[day]T[hour]:[minute][optional [:[second][optional [.[subsecond]]]]]"))
            .map(PrimitiveDateTime::assume_utc)
    }).map_err(|_| Failure::InvalidSchedule)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Schedule {
    version: i64,
    scheduled_at: String,
    status: Option<StatusRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum StatusRequest {
    Scheduled,
    Published,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    version: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    version: i64,
    action: String,
    scheduled_at: Option<String>,
}

#[derive(Serialize)]
struct Queue {
    items: Vec<ScheduledDraft>,
    page: u32,
    more: bool,
}

impl Service {
    async fn schedule(
        &self,
        actor: Staff,
        slug: &str,
        version: i64,
        at: Option<&str>,
    ) -> Result<i64> {
        let _guard = self.staff_lock(actor, Some(slug)).await?;
        if let Some(at) = at {
            let draft = self.checked_draft(slug, version).await?;
            // Partial drafts are valid in the editor, but cannot be approved.
            if draft.title.trim().is_empty() || draft.body.trim().is_empty() {
                return Err(Failure::Invalid);
            }
            if at <= utc(OffsetDateTime::now_utc())?.as_str() {
                return Err(Failure::InvalidSchedule);
            }
        }
        self.db
            .schedule_draft(slug, version, at)
            .await?
            .ok_or(Failure::DraftChanged)
    }

    async fn publish_due_posts(&self, now: OffsetDateTime) -> Result<()> {
        let cutoff = utc(now)?;
        let mut after = None;
        loop {
            let mut batch = self.db.due_drafts(&cutoff, after.as_ref()).await?;
            for row in &batch {
                // A competing scan, edit, cancellation or trash move may have
                // won since this read. Only the exact version can be consumed.
                match self
                    .release(None, &row.slug, row.version, None, Some(&row.scheduled_at))
                    .await
                {
                    Ok(()) | Err(Failure::DraftChanged) => {}
                    Err(error) => tracing::warn!(
                        ?error,
                        version = row.version,
                        "scheduled draft remains pending"
                    ),
                }
            }
            let Some(last) = batch.pop() else {
                return Ok(());
            };
            after = Some(last);
        }
    }

    async fn queue(&self, actor: Staff, page: u32) -> Result<Queue> {
        let start = offset(page)?;
        self.publish_due_posts(OffsetDateTime::now_utc()).await?;
        let mut items = self
            .db
            .scheduled_for(actor.scope(), PAGE_SIZE + 1, start)
            .await?;
        if items.is_empty() && page > 1 {
            return Err(Failure::Missing);
        }
        let more = items.len() > PAGE_SIZE as usize;
        items.truncate(PAGE_SIZE as usize);
        Ok(Queue { items, page, more })
    }

    async fn sweep(&self) {
        if self.site.get().is_some()
            && let Err(error) = self.publish_due_posts(OffsetDateTime::now_utc()).await
        {
            tracing::warn!(?error, "scheduled publication scan failed");
        }
    }
}

pub(super) async fn start(state: &App) {
    // Catch up before the first public request, then never keep a router alive.
    state.sweep().await;
    let weak = Arc::downgrade(state);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let Some(state) = weak.upgrade() else { return };
            state.sweep().await;
        }
    });
}

async fn list(
    State(s): State<App>,
    actor: Staff,
    Query(q): Query<Pagination>,
) -> Result<Json<Success<Queue>>> {
    Ok(ok(s.queue(actor, q.page).await?))
}

async fn set(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Json(input): Json<Schedule>,
) -> Result<Response> {
    let at = parse(&input.scheduled_at)?;
    let instant = utc(at)?;
    // Preserve the immediate-release semantics of the old JSON endpoint.
    let due = at <= OffsetDateTime::now_utc();
    if due || matches!(input.status, Some(StatusRequest::Published)) {
        s.release(
            Some(actor),
            &slug,
            input.version,
            None,
            due.then_some(instant.as_str()),
        )
        .await?;
        return Ok(ok(json!({"slug":slug, "published":true, "scheduled_at":null})).into_response());
    }
    let version = s
        .schedule(actor, &slug, input.version, Some(&instant))
        .await?;
    Ok(
        ok(json!({"slug":slug, "published":false, "version":version, "scheduled_at":instant}))
            .into_response(),
    )
}

async fn cancel(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Json(input): Json<Cancel>,
) -> Result<Response> {
    let version = s.schedule(actor, &slug, input.version, None).await?;
    Ok(ok(json!({"slug":slug,"version":version,"scheduled_at":null})).into_response())
}

#[derive(Deserialize)]
struct Browse {
    page: Option<u32>,
    notice: Option<String>,
}

async fn index(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Query(q): Query<Browse>,
) -> Result<Response> {
    let queue = match s.queue(actor, q.page.unwrap_or(1)).await {
        Err(Failure::Missing) => return Ok(public::not_found(&s, l)),
        result => result?,
    };
    Ok(Html(
        s.page(l)
            .scheduled(&queue.items, queue.page, queue.more, q.notice.as_deref()),
    )
    .into_response())
}

async fn submit(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    Form(input): Form<Action>,
) -> Result<Response> {
    let result = match (input.action.as_str(), input.scheduled_at.as_deref()) {
        ("cancel", None) => s
            .schedule(actor, &slug, input.version, None)
            .await
            .map(|_| "cancelled"),
        ("publish", None) => s
            .publish_draft(actor, &slug, input.version, None)
            .await
            .map(|_| "published"),
        ("schedule", Some(value)) => match parse(value).and_then(utc) {
            Ok(at) => s
                .schedule(actor, &slug, input.version, Some(&at))
                .await
                .map(|_| "saved"),
            Err(error) => Err(error),
        },
        _ => Err(Failure::Invalid),
    };
    Ok(match result {
        Ok(notice) => redirect(l, &format!("/admin/scheduled?notice={notice}")),
        Err(e) => (
            e.details().0,
            Html(s.page(l).schedule_error(&slug, e.message(l))),
        )
            .into_response(),
    })
}
