//! Bounded, process-local performance observations.
//!
//! This migration intentionally does not read the legacy performance table or
//! host metrics. The request guard records a small ring of request timings,
//! which gives the admin tools useful cold-start behaviour without adding a
//! database write to every request.

use super::*;
mod page;
use axum::extract::rejection::QueryRejection;
pub(super) use page::routes;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex as StdMutex,
};
use time::{Duration as TimeDuration, OffsetDateTime, format_description::well_known::Rfc3339};

const CAPACITY: usize = 10_000;

#[derive(Clone, Debug)]
pub(super) struct Metric {
    pub(super) id: u64,
    pub(super) endpoint: String,
    pub(super) method: String,
    pub(super) status_code: u16,
    pub(super) response_time_ms: u64,
    pub(super) created_at: OffsetDateTime,
}

#[derive(Default)]
struct Ring {
    last_id: u64,
    metrics: VecDeque<Metric>,
}

#[derive(Default)]
pub(super) struct Store {
    ring: StdMutex<Ring>,
}

type Params<T> = std::result::Result<Query<T>, QueryRejection>;

#[derive(Deserialize, Default)]
struct LimitQuery {
    limit: Option<usize>,
}

#[derive(Deserialize, Default)]
struct DaysQuery {
    days: Option<i64>,
}

#[derive(Serialize)]
pub(super) struct SlowEndpoint {
    endpoint: String,
    method: String,
    avg_response_time_ms: f64,
    request_count: usize,
}

#[derive(Serialize)]
pub(super) struct PeriodStats {
    pub(super) total_requests: usize,
    pub(super) avg_response_time_ms: f64,
    pub(super) p50_response_time_ms: u64,
    pub(super) max_response_time_ms: u64,
    pub(super) p95_response_time_ms: u64,
    pub(super) p99_response_time_ms: u64,
    pub(super) error_count: usize,
    pub(super) error_rate: f64,
    pub(super) slow_endpoints: Vec<SlowEndpoint>,
}

#[derive(Serialize)]
struct SlowRequest {
    id: u64,
    endpoint: String,
    method: String,
    status_code: u16,
    response_time_ms: u64,
    user_agent: Option<String>,
    ip: Option<String>,
    created_at: String,
}

#[derive(Serialize)]
struct StatusBucket {
    status_code: u16,
    count: usize,
}

#[derive(Serialize)]
struct DailyBucket {
    date: String,
    count: usize,
    avg_response_time_ms: f64,
}

#[derive(Serialize)]
struct StorageData {
    total_count: usize,
    earliest_record: Option<String>,
    latest_record: Option<String>,
    status_breakdown: Vec<StatusBucket>,
    daily_breakdown: Vec<DailyBucket>,
    queried_at: String,
}

#[derive(Serialize)]
struct CleanupData {
    success: bool,
    deleted_count: usize,
    cutoff_date: String,
    remaining_count: usize,
}

impl Store {
    pub(super) fn record(
        &self,
        endpoint: &str,
        method: &str,
        status_code: u16,
        response_time_ms: u64,
    ) {
        self.record_at(
            endpoint,
            method,
            status_code,
            response_time_ms,
            OffsetDateTime::now_utc(),
        );
    }

    pub(super) fn record_at(
        &self,
        endpoint: &str,
        method: &str,
        status_code: u16,
        response_time_ms: u64,
        created_at: OffsetDateTime,
    ) {
        let endpoint = endpoint
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .chars()
            .take(500)
            .collect();
        let method = method.chars().take(10).collect();
        let mut ring = self
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ring.last_id = ring.last_id.saturating_add(1);
        let id = ring.last_id;
        if ring.metrics.len() == CAPACITY {
            ring.metrics.pop_front();
        }
        ring.metrics.push_back(Metric {
            id,
            endpoint,
            method,
            status_code,
            response_time_ms,
            created_at,
        });
    }

    pub(super) fn snapshot(&self) -> Vec<Metric> {
        self.ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .metrics
            .iter()
            .cloned()
            .collect()
    }

    fn cleanup(&self, cutoff: OffsetDateTime) -> (usize, usize) {
        let mut ring = self
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = ring.metrics.len();
        ring.metrics.retain(|metric| metric.created_at >= cutoff);
        (before - ring.metrics.len(), ring.metrics.len())
    }
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/admin/performance/summary", get(summary))
        .route("/api/admin/performance/slow", get(slow))
        .route("/api/admin/performance/storage", get(storage))
        .route(
            "/api/admin/performance/cleanup",
            axum::routing::delete(cleanup),
        )
}

async fn summary(State(s): State<App>, _actor: Staff) -> Result<Json<serde_json::Value>> {
    let now = OffsetDateTime::now_utc();
    let metrics = s.performance.snapshot();
    let last_24h = period_stats(&metrics, now - TimeDuration::hours(24));
    let last_7d = period_stats(&metrics, now - TimeDuration::days(7));
    Ok(Json(json!({
        "last_24h": last_24h,
        "last_7d": last_7d,
        "timestamp": timestamp(now),
    })))
}

async fn slow(
    State(s): State<App>,
    _actor: Staff,
    query: Params<LimitQuery>,
) -> Result<Json<Vec<SlowRequest>>> {
    let limit = query.map_err(|_| Failure::Invalid)?.limit.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return Err(Failure::Invalid);
    }
    Ok(Json(slow_requests(
        s.performance.snapshot(),
        OffsetDateTime::now_utc(),
        limit,
    )))
}

fn slow_requests(mut metrics: Vec<Metric>, now: OffsetDateTime, limit: usize) -> Vec<SlowRequest> {
    let cutoff = now - TimeDuration::days(7);
    metrics.retain(|metric| metric.created_at >= cutoff);
    metrics.sort_by(|left, right| {
        right
            .response_time_ms
            .cmp(&left.response_time_ms)
            .then_with(|| right.id.cmp(&left.id))
    });
    metrics
        .into_iter()
        .take(limit)
        .map(|metric| SlowRequest {
            id: metric.id,
            endpoint: metric.endpoint,
            method: metric.method,
            status_code: metric.status_code,
            response_time_ms: metric.response_time_ms,
            user_agent: None,
            ip: None,
            created_at: timestamp(metric.created_at),
        })
        .collect()
}

async fn storage(State(s): State<App>, _actor: Staff) -> Result<Json<StorageData>> {
    Ok(Json(storage_data(
        &s.performance.snapshot(),
        OffsetDateTime::now_utc(),
    )))
}

fn storage_data(metrics: &[Metric], now: OffsetDateTime) -> StorageData {
    let earliest = metrics.iter().map(|metric| metric.created_at).min();
    let latest = metrics.iter().map(|metric| metric.created_at).max();
    let mut statuses = BTreeMap::<u16, usize>::new();
    let mut days = BTreeMap::<String, (usize, u128)>::new();
    let cutoff = now - TimeDuration::days(7);
    for metric in metrics {
        *statuses.entry(metric.status_code).or_default() += 1;
        if metric.created_at >= cutoff {
            let key = metric.created_at.date().to_string();
            let entry = days.entry(key).or_default();
            entry.0 += 1;
            entry.1 += u128::from(metric.response_time_ms);
        }
    }
    let status_breakdown = statuses
        .into_iter()
        .map(|(status_code, count)| StatusBucket { status_code, count })
        .collect();
    let daily_breakdown = days
        .into_iter()
        .map(|(date, (count, total))| DailyBucket {
            date,
            count,
            avg_response_time_ms: round2(total as f64 / count as f64),
        })
        .collect();
    StorageData {
        total_count: metrics.len(),
        earliest_record: earliest.map(timestamp),
        latest_record: latest.map(timestamp),
        status_breakdown,
        daily_breakdown,
        queried_at: timestamp(now),
    }
}

async fn cleanup(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    query: Params<DaysQuery>,
) -> Result<Json<CleanupData>> {
    let days = query.map_err(|_| Failure::Invalid)?.days.unwrap_or(30);
    clean(&s, actor, &headers, days).await.map(Json)
}

async fn clean(s: &Service, actor: Staff, headers: &HeaderMap, days: i64) -> Result<CleanupData> {
    if !(1..=365).contains(&days) {
        return Err(Failure::Invalid);
    }
    let _guard = s.active_staff_lock(actor, headers).await?;
    let cutoff = OffsetDateTime::now_utc() - TimeDuration::days(days);
    let (deleted_count, remaining_count) = s.performance.cleanup(cutoff);
    Ok(CleanupData {
        success: true,
        deleted_count,
        cutoff_date: timestamp(cutoff),
        remaining_count,
    })
}

pub(super) fn period_stats(metrics: &[Metric], cutoff: OffsetDateTime) -> PeriodStats {
    let window = metrics
        .iter()
        .filter(|metric| metric.created_at >= cutoff)
        .collect::<Vec<_>>();
    let total_requests = window.len();
    let error_count = window
        .iter()
        .filter(|metric| metric.status_code >= 400)
        .count();
    let mut times = window
        .iter()
        .map(|metric| metric.response_time_ms)
        .collect::<Vec<_>>();
    times.sort_unstable();
    let sum = times.iter().map(|time| u128::from(*time)).sum::<u128>();
    let avg = if total_requests == 0 {
        0.0
    } else {
        sum as f64 / total_requests as f64
    };
    let mut grouped = BTreeMap::<(&str, &str), (u128, usize)>::new();
    for metric in window {
        let entry = grouped
            .entry((&metric.endpoint, &metric.method))
            .or_default();
        entry.0 += u128::from(metric.response_time_ms);
        entry.1 += 1;
    }
    let mut ranked = grouped.into_iter().collect::<Vec<_>>();
    // Rank by the full average, rounding only the five values exposed on the wire.
    ranked.sort_by(|(_, (a, n)), (_, (b, m))| (b * *n as u128).cmp(&(a * *m as u128)));
    let slow_endpoints = ranked
        .into_iter()
        .take(5)
        .map(|((endpoint, method), (sum, count))| SlowEndpoint {
            endpoint: endpoint.to_owned(),
            method: method.to_owned(),
            avg_response_time_ms: round2(sum as f64 / count as f64),
            request_count: count,
        })
        .collect();
    PeriodStats {
        total_requests,
        avg_response_time_ms: round2(avg),
        p50_response_time_ms: percentile(&times, 0.50),
        max_response_time_ms: times.last().copied().unwrap_or(0),
        p95_response_time_ms: percentile(&times, 0.95),
        p99_response_time_ms: percentile(&times, 0.99),
        error_count,
        error_rate: round2(error_count as f64 / total_requests.max(1) as f64 * 100.0),
        slow_endpoints,
    }
}

pub(super) fn percentile(times: &[u64], fraction: f64) -> u64 {
    if times.is_empty() {
        return 0;
    }
    let index = ((times.len() as f64 * fraction) as usize).min(times.len() - 1);
    times[index]
}

pub(super) fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

pub(super) fn timestamp(value: OffsetDateTime) -> String {
    value
        .format(&Rfc3339)
        .unwrap_or_else(|_| value.unix_timestamp().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_returns_zero_for_empty_and_upper_sample_for_nonempty() {
        assert_eq!(percentile(&[], 0.95), 0);
        assert_eq!(percentile(&[10, 20, 30, 40], 0.95), 40);
    }

    #[test]
    fn period_stats_uses_all_requests_as_the_error_rate_denominator() {
        let store = Store::default();
        store.record("/fast", "GET", 200, 10);
        store.record("/slow", "GET", 500, 100);
        let stats = period_stats(
            &store.snapshot(),
            OffsetDateTime::now_utc() - TimeDuration::minutes(1),
        );
        assert_eq!(stats.total_requests, 2);
        assert_eq!(stats.error_count, 1);
        assert_eq!(stats.error_rate, 50.0);
    }

    #[test]
    fn cleanup_keeps_recent_observations_and_reports_removed_count() {
        let store = Store::default();
        store.record("/health", "GET", 200, 1);
        let (deleted, remaining) = store.cleanup(OffsetDateTime::now_utc() - TimeDuration::days(1));
        assert_eq!(deleted, 0);
        assert_eq!(remaining, 1);
    }

    #[test]
    fn store_drops_oldest_observations_at_the_capacity_boundary() {
        let store = Store::default();
        for _ in 0..=CAPACITY {
            store.record("/health", "GET", 200, 1);
        }
        let snapshot = store.snapshot();
        assert_eq!(snapshot.len(), CAPACITY);
        assert_eq!(snapshot[0].id, 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_recorders_keep_a_valid_bounded_snapshot() {
        let store = std::sync::Arc::new(Store::default());
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let store = std::sync::Arc::clone(&store);
            tasks.push(tokio::spawn(async move {
                for _ in 0..200 {
                    store.record("/health", "GET", 200, 1);
                }
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(store.snapshot().len(), 1_600);
    }

    #[test]
    fn empty_storage_and_periods_have_stable_shapes() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let storage = storage_data(&[], now);
        assert!(storage.earliest_record.is_none() && storage.latest_record.is_none());
        assert!(storage.status_breakdown.is_empty() && storage.daily_breakdown.is_empty());
        assert_eq!(storage.total_count, 0);
        let period = period_stats(&[], now);
        assert_eq!(period.error_rate, 0.0);
        assert_eq!(period.avg_response_time_ms, 0.0);
        assert_eq!(period.max_response_time_ms, 0);
        assert!(period.slow_endpoints.is_empty());
        assert!(slow_requests(vec![], now, 20).is_empty());
    }

    #[test]
    fn rolling_window_bounds_out_of_order_cleanup_and_ids_are_consistent() {
        let store = Store::default();
        let now = OffsetDateTime::UNIX_EPOCH + TimeDuration::days(10);
        let cutoff = now - TimeDuration::days(7);
        store.record_at("/now", "GET", 404, 8, now);
        store.record_at(
            "/old",
            "GET",
            503,
            999,
            cutoff - TimeDuration::milliseconds(1),
        );
        store.record_at("/then", "POST", 200, 24, cutoff);
        store.record_at("/now", "GET", 200, 24, now);
        let rows = store.snapshot();
        let data = storage_data(&rows, now);
        assert_eq!(data.total_count, 4);
        assert_eq!(
            data.status_breakdown
                .iter()
                .map(|b| (b.status_code, b.count))
                .collect::<Vec<_>>(),
            [(200, 2), (404, 1), (503, 1)]
        );
        assert_eq!(data.daily_breakdown.len(), 2);
        assert_eq!(data.daily_breakdown[1].avg_response_time_ms, 16.0);
        assert_eq!(data.daily_breakdown[0].date, "1970-01-04");
        assert_eq!(
            period_stats(&rows, now - TimeDuration::days(1)).total_requests,
            2
        );
        let week = period_stats(&rows, cutoff);
        assert_eq!(week.total_requests, 3);
        assert_eq!(week.error_rate, 33.33);
        assert_eq!(week.slow_endpoints[1].request_count, 2);
        let slow = slow_requests(rows, now, 2);
        assert_eq!((slow[0].id, slow[1].id), (4, 3));
        assert_eq!(store.cleanup(cutoff), (1, 3));
        assert_eq!(store.cleanup(cutoff), (0, 3));
        assert_eq!(store.cleanup(now + TimeDuration::seconds(1)), (3, 0));
        store.record("/new", "GET", 200, 0);
        assert_eq!(store.snapshot()[0].id, 5);
    }

    #[test]
    fn endpoint_method_bounds_grouping_and_percentiles_match_the_wire_limits() {
        let store = Store::default();
        store.record(&"字".repeat(501), "ABCDEFGHIJK", 200, 0);
        for i in 1..=100 {
            store.record(
                &format!("/{}?ignored", i % 7),
                if i % 2 == 0 { "POST" } else { "GET" },
                200,
                i,
            );
        }
        let metrics = store.snapshot();
        assert_eq!(metrics[0].endpoint.chars().count(), 500);
        assert_eq!(metrics[0].method, "ABCDEFGHIJ");
        assert!(!metrics[1].endpoint.contains('?'));
        let stats = period_stats(&metrics[1..], OffsetDateTime::UNIX_EPOCH);
        assert_eq!(
            (stats.p95_response_time_ms, stats.p99_response_time_ms),
            (96, 100)
        );
        assert_eq!(stats.slow_endpoints.len(), 5);
        assert!(stats.slow_endpoints.iter().all(|r| r.request_count <= 8));
    }

    #[test]
    fn concurrent_cleanup_and_records_leave_a_monotone_bounded_ring() {
        let store = Store::default();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..3000 {
                        store.record("/route", "GET", 200, 3);
                    }
                });
            }
            scope.spawn(|| {
                for _ in 0..20 {
                    store.cleanup(OffsetDateTime::UNIX_EPOCH);
                    let rows = store.snapshot();
                    assert!(rows.len() <= CAPACITY && rows.windows(2).all(|w| w[0].id < w[1].id));
                }
            });
        });
        let rows = store.snapshot();
        assert_eq!(rows.len(), CAPACITY);
        assert_eq!((rows[0].id, rows[CAPACITY - 1].id), (2001, 12000));
    }
}
