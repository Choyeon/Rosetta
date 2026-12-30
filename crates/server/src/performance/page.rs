use super::*;
use axum::Form;
use rosetta_web::performance::{PATH, Report, RequestRow, Window};

const PAGE_SIZE: usize = 10;

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new().route(&l.path(PATH), get(index).post(clean_form))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Filter {
    limit: Option<usize>,
    page: Option<u32>,
    status: Option<u16>,
}

fn window(period: PeriodStats) -> Window {
    Window {
        requests: period.total_requests,
        errors: period.error_count,
        error_rate: period.error_rate,
        mean: period.avg_response_time_ms,
        max: period.max_response_time_ms,
        p95: period.p95_response_time_ms,
        p99: period.p99_response_time_ms,
        slowest: period
            .slow_endpoints
            .into_iter()
            .map(|e| {
                (
                    format!("{} {}", e.method, e.endpoint),
                    e.avg_response_time_ms,
                    e.request_count,
                )
            })
            .collect(),
    }
}

fn report(
    s: &Service,
    l: Lang,
    filters: Filter,
    cleaned: Option<CleanupData>,
) -> Result<Html<String>> {
    let limit = filters.limit.unwrap_or(20);
    let page = filters.page.unwrap_or(1);
    let status = filters.status.unwrap_or(0);
    if !(1..=100).contains(&limit) || page == 0 || !matches!(status, 0 | 2..=5) {
        return Err(Failure::Invalid);
    }
    if page as usize > limit.div_ceil(PAGE_SIZE) {
        return Err(Failure::Missing);
    }
    let now = OffsetDateTime::now_utc();
    let mut snapshot = s.performance.snapshot();
    let data = storage_data(&snapshot, now);
    let day = window(period_stats(&snapshot, now - TimeDuration::hours(24)));
    let week = window(period_stats(&snapshot, now - TimeDuration::days(7)));
    snapshot.retain(|row| status == 0 || row.status_code / 100 == status);
    let offset = (page as usize - 1) * PAGE_SIZE;
    let slow = slow_requests(snapshot, now, limit);
    if page > 1 && offset >= slow.len() {
        return Err(Failure::Missing);
    }
    let more = slow.len() > offset + PAGE_SIZE;
    let rows = slow
        .into_iter()
        .skip(offset)
        .take(PAGE_SIZE)
        .map(|row| RequestRow {
            route: format!("{} {}", row.method, row.endpoint),
            status: row.status_code,
            ms: row.response_time_ms,
            time: row.created_at,
        })
        .collect();
    Ok(Html(
        s.page(l).performance(&Report {
            day,
            week,
            rows,
            total: data.total_count,
            status_counts: data
                .status_breakdown
                .into_iter()
                .map(|row| (row.status_code, row.count))
                .collect(),
            daily: data
                .daily_breakdown
                .into_iter()
                .map(|row| (row.date, row.count, row.avg_response_time_ms))
                .collect(),
            page,
            more,
            status,
            limit,
            cleaned: cleaned.map(|result| (result.deleted_count, result.remaining_count)),
        }),
    ))
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _actor: Staff,
    params: Params<Filter>,
) -> Result<Html<String>> {
    report(&s, l, params.map_err(|_| Failure::Invalid)?.0, None)
}

#[derive(Deserialize)]
struct Cleanup {
    days: i64,
    confirm: Option<String>,
}

async fn clean_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    headers: HeaderMap,
    Form(data): Form<Cleanup>,
) -> Result<Html<String>> {
    if data.confirm.as_deref() != Some("delete") {
        return Err(Failure::Invalid);
    }
    let result = clean(&s, actor, &headers, data.days).await?;
    report(&s, l, Filter::default(), Some(result))
}
