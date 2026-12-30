//! Process-local monitoring projections used by the admin dashboard.
//!
//! The legacy monitoring endpoints mixed host probes, database history and
//! edge visit logs. The default dashboard only exposes bounded performance
//! observations. Visit detail and reporting use separate opt-in synthetic data.

use super::*;
mod page;
mod visits;
use axum::extract::rejection::QueryRejection;
use serde_json::Value;
use time::{Duration as TimeDuration, OffsetDateTime};
pub use visits::{Pageview, SyntheticVisits};

pub(super) use page::routes;

type Params<T> = std::result::Result<Query<T>, QueryRejection>;

const DEFAULT_PERIOD_MINUTES: i64 = 60;
const MAX_PERIOD_MINUTES: i64 = 1_440;
const DEFAULT_TREND_DAYS: i64 = 7;
const MAX_TREND_DAYS: i64 = 30;

#[derive(Deserialize, Default)]
struct PeriodQuery {
    period: Option<i64>,
}

#[derive(Deserialize, Default)]
struct TrendQuery {
    days: Option<i64>,
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/monitoring/health", get(health))
        .route("/api/monitoring/stats", get(stats))
        .route("/api/monitoring/visits", get(visits::list))
        .route("/api/monitoring/pageviews", post(visits::report))
        .route("/api/monitoring/visits/summary", get(visits_summary))
        .route("/api/monitoring/performance", get(performance))
        .route(
            "/api/monitoring/performance/summary",
            get(performance_summary),
        )
        .route("/api/monitoring/database", get(database))
        .route("/api/monitoring/cache", get(cache))
        .route("/api/monitoring/trends", get(trends))
        .layer(DefaultBodyLimit::max(32 * 1024))
}

fn observations(s: &Service) -> Vec<performance::Metric> {
    s.performance.snapshot()
}

fn average<'a>(metrics: impl Iterator<Item = &'a performance::Metric>) -> f64 {
    let (count, total) = metrics.fold((0usize, 0u128), |(count, total), metric| {
        (count + 1, total + u128::from(metric.response_time_ms))
    });
    if count == 0 {
        return 0.0;
    }
    performance::round2(total as f64 / count as f64)
}

fn date_label(date: time::Date) -> String {
    format!("{:02}-{:02}", date.month() as u8, date.day())
}

fn count_on(metrics: &[performance::Metric], date: time::Date) -> usize {
    metrics
        .iter()
        .filter(|metric| metric.created_at.date() == date)
        .count()
}

fn first_timestamp(metrics: &[performance::Metric]) -> Option<String> {
    metrics
        .iter()
        .map(|metric| metric.created_at)
        .min()
        .map(performance::timestamp)
}

fn trend(metrics: &[performance::Metric], now: OffsetDateTime, days: i64) -> Vec<Value> {
    let today = now.date();
    (0..days)
        .rev()
        .map(|offset| {
            let date = today - TimeDuration::days(offset);
            json!({"date": date_label(date), "value": count_on(metrics, date)})
        })
        .collect()
}

fn validate_period(query: Params<PeriodQuery>) -> Result<i64> {
    let period = query
        .map_err(|_| Failure::Invalid)?
        .period
        .unwrap_or(DEFAULT_PERIOD_MINUTES);
    (1..=MAX_PERIOD_MINUTES)
        .contains(&period)
        .then_some(period)
        .ok_or(Failure::Invalid)
}

fn validate_days(query: Params<TrendQuery>) -> Result<i64> {
    let days = query
        .map_err(|_| Failure::Invalid)?
        .days
        .unwrap_or(DEFAULT_TREND_DAYS);
    (1..=MAX_TREND_DAYS)
        .contains(&days)
        .then_some(days)
        .ok_or(Failure::Invalid)
}

/// Liveness stays cheap. Readiness also requires a live, installed database.
pub(super) async fn ready(State(s): State<App>) -> Response {
    if s.site.get().is_some()
        && matches!(
            tokio::time::timeout(Duration::from_secs(2), s.db.site_name()).await,
            Ok(Ok(Some(_)))
        )
    {
        return ok(json!({"status":"ready"})).into_response();
    }
    (
        Status::SERVICE_UNAVAILABLE,
        Json(json!({"success":false,"error_code":"NOT_READY"})),
    )
        .into_response()
}

async fn health(State(s): State<App>) -> Result<Json<Value>> {
    let has_process_snapshot = !observations(&s).is_empty();
    let probe_note = if has_process_snapshot {
        "仅验证进程内性能快照，未探测外部数据库或缓存"
    } else {
        "进程内性能快照为空，未探测外部数据库或缓存"
    };
    Ok(Json(json!({
        "status": "degraded",
        "timestamp": performance::timestamp(OffsetDateTime::now_utc()),
        "checks": {
            "database": {"status": "degraded", "error": probe_note},
            "cache": {"status": "degraded", "error": probe_note}
        }
    })))
}

async fn stats(State(s): State<App>, _actor: Staff) -> Result<Json<Value>> {
    let now = OffsetDateTime::now_utc();
    let metrics = observations(&s);
    let today = now.date();
    let today_metrics = metrics
        .iter()
        .filter(|metric| metric.created_at.date() == today)
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "database": {
            "users_count": 0,
            "posts_count": 0,
            "published_posts_count": 0,
            "comments_count": 0,
            "active_comments_count": 0
        },
        "cache": {"type": "memory", "connected": true},
        "requests": {
            "total_requests": metrics.len(),
            "today_requests": today_metrics.len(),
            "avg_latency_ms": average(metrics.iter())
        },
        "memory": {"rss_mb": 0.0, "vms_mb": 0.0, "percent": 0.0},
        "cpu": {"percent": 0.0, "count": Value::Null},
        "visits": {"total": metrics.len(), "today": today_metrics.len()},
        "uptime_seconds": 0.0,
        "timestamp": performance::timestamp(now)
    })))
}

async fn visits_summary(
    State(s): State<App>,
    _actor: Staff,
    source: visits::Source,
) -> Result<Json<Value>> {
    let now = OffsetDateTime::now_utc();
    if let Some(Extension(visits)) = source {
        return Ok(Json(visits.summary(now)));
    }
    let metrics = observations(&s);
    let today = now.date();
    let yesterday = today - TimeDuration::days(1);
    let week_start = today - TimeDuration::days(6);
    let month_start = today - TimeDuration::days(29);
    let today_count = count_on(&metrics, today);
    let yesterday_count = count_on(&metrics, yesterday);
    let week = metrics
        .iter()
        .filter(|metric| metric.created_at.date() >= week_start)
        .count();
    let month = metrics
        .iter()
        .filter(|metric| metric.created_at.date() >= month_start)
        .count();
    let growth = if yesterday_count == 0 {
        0.0
    } else {
        performance::round2(
            (today_count as f64 - yesterday_count as f64) / yesterday_count as f64 * 100.0,
        )
    };
    Ok(Json(json!({
        "total": metrics.len(),
        "today": today_count,
        "yesterday": yesterday_count,
        "week": week,
        "month": month,
        "unique_ips_today": 0,
        "trend": trend(&metrics, now, DEFAULT_TREND_DAYS),
        "growth": growth,
        "retention_days": 0,
        "data_since": first_timestamp(&metrics)
    })))
}

async fn performance(
    State(s): State<App>,
    _actor: Staff,
    query: Params<PeriodQuery>,
) -> Result<Json<Value>> {
    let period = validate_period(query)?;
    let now = OffsetDateTime::now_utc();
    let metrics = observations(&s);
    let cutoff = now - TimeDuration::minutes(period);
    let window = metrics
        .iter()
        .filter(|metric| metric.created_at >= cutoff)
        .collect::<Vec<_>>();
    let mut latencies = window
        .iter()
        .map(|metric| metric.response_time_ms)
        .collect::<Vec<_>>();
    if latencies.is_empty() {
        return Ok(Json(json!({
            "avg_latency": 0.0,
            "p50_latency": 0.0,
            "p95_latency": 0.0,
            "p99_latency": 0.0,
            "requests_per_minute": 0.0,
            "error_count": 0,
            "window_requests": 0,
            "error_rate": 0.0
        })));
    }
    latencies.sort_unstable();
    let errors = window
        .iter()
        .filter(|metric| metric.status_code >= 400)
        .count();
    let total = latencies.len();
    Ok(Json(json!({
        "avg_latency": average(window.iter().copied()),
        "p50_latency": performance::percentile(&latencies, 0.50),
        "p95_latency": performance::percentile(&latencies, 0.95),
        "p99_latency": performance::percentile(&latencies, 0.99),
        "requests_per_minute": total as f64 / period as f64,
        "sample_count": total,
        "error_count": errors,
        "window_requests": total,
        "error_rate": performance::round2(errors as f64 / total as f64 * 100.0)
    })))
}

async fn performance_summary(State(s): State<App>, _actor: Staff) -> Result<Json<Value>> {
    let now = OffsetDateTime::now_utc();
    let metrics = observations(&s);
    let day = performance::period_stats(&metrics, now - TimeDuration::hours(24));
    let week = performance::period_stats(&metrics, now - TimeDuration::days(7));
    Ok(Json(json!({
        "last_24h": {
            "avg_response_time_ms": day.avg_response_time_ms,
            "p50_response_time_ms": day.p50_response_time_ms,
            "p95_response_time_ms": day.p95_response_time_ms,
            "p99_response_time_ms": day.p99_response_time_ms,
            "total_requests": day.total_requests,
            "error_count": day.error_count,
            "window_requests": day.total_requests,
            "error_rate": day.error_rate
        },
        "last_7d": {
            "avg_response_time_ms": week.avg_response_time_ms,
            "p50_response_time_ms": week.p50_response_time_ms,
            "p95_response_time_ms": week.p95_response_time_ms,
            "p99_response_time_ms": week.p99_response_time_ms,
            "total_requests": week.total_requests,
            "error_count": week.error_count,
            "window_requests": week.total_requests,
            "error_rate": week.error_rate
        }
    })))
}

async fn database(State(_s): State<App>, _actor: Staff) -> Result<Json<Value>> {
    Ok(Json(json!({
        "pool": {"size": 0, "checked_in": 0, "checked_out": 0, "overflow": 0},
        "table_sizes": {"users": 0, "posts": 0},
        "database_url": Value::Null
    })))
}

async fn cache(State(_s): State<App>, _actor: Staff) -> Result<Json<Value>> {
    Ok(Json(json!({
        "type": "memory",
        "connected": true,
        "metrics": {
            "total_keys": 0,
            "hit_rate": 0.0,
            "miss_rate": 0.0,
            "used_memory_human": "unavailable",
            "connected_clients": 0,
            "total_commands_processed": 0
        }
    })))
}

async fn trends(
    State(s): State<App>,
    _actor: Staff,
    query: Params<TrendQuery>,
) -> Result<Json<Value>> {
    let days = validate_days(query)?;
    let now = OffsetDateTime::now_utc();
    let metrics = observations(&s);
    let today = now.date();
    let dates = (0..days)
        .rev()
        .map(|offset| today - TimeDuration::days(offset))
        .collect::<Vec<_>>();
    let visits = dates
        .iter()
        .map(|date| json!({"date": date_label(*date), "count": count_on(&metrics, *date)}))
        .collect::<Vec<_>>();
    let empty = dates
        .iter()
        .map(|date| json!({"date": date_label(*date), "count": 0}))
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "posts": empty,
        "comments": empty,
        "users": empty,
        "visits": visits
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trend_labels_are_fixed_and_bounded() {
        let now = OffsetDateTime::from_unix_timestamp(0).unwrap();
        let store = performance::Store::default();
        store.record_at("/", "GET", 200, 1, now);
        assert_eq!(trend(&store.snapshot(), now, 2).len(), 2);
        assert_eq!(trend(&store.snapshot(), now, 2)[1]["value"], 1);
    }

    #[test]
    fn empty_observations_have_zero_unique_ips_and_no_data_since() {
        let empty = Vec::new();
        assert_eq!(first_timestamp(&empty), None);
        assert_eq!(count_on(&empty, OffsetDateTime::UNIX_EPOCH.date()), 0);
    }
}
