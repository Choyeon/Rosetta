use super::*;
use rosetta_web::monitoring::{Latency, PATH, Report, Window};

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new().route(&l.path(PATH), get(index)).route(
        &l.path(rosetta_web::monitoring::visits::PATH),
        get(visits::page),
    )
}

fn window(period: performance::PeriodStats) -> Window {
    Window {
        requests: period.total_requests,
        errors: period.error_count,
        error_rate: period.error_rate,
        mean: period.avg_response_time_ms,
        p50: period.p50_response_time_ms,
        p95: period.p95_response_time_ms,
        p99: period.p99_response_time_ms,
    }
}

fn report(s: &Service) -> Report {
    let now = OffsetDateTime::now_utc();
    let metrics = observations(s);
    let today = now.date();
    let today_rows = metrics
        .iter()
        .filter(|metric| metric.created_at.date() == today)
        .collect::<Vec<_>>();
    let latest = metrics.iter().max_by_key(|metric| metric.id);
    let latency = latest.map_or(Latency::default(), |metric| Latency {
        latest_ms: metric.response_time_ms,
        sample_count: metrics.len(),
    });
    let trend = (0..7)
        .rev()
        .map(|offset| {
            let date = today - TimeDuration::days(offset);
            (date_label(date), count_on(&metrics, date))
        })
        .collect();
    Report {
        health: "degraded".to_owned(),
        total_requests: metrics.len(),
        today_requests: today_rows.len(),
        average_latency: average(metrics.iter()),
        latency,
        day: window(performance::period_stats(
            &metrics,
            now - TimeDuration::hours(24),
        )),
        week: window(performance::period_stats(
            &metrics,
            now - TimeDuration::days(7),
        )),
        trend,
    }
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _actor: Staff,
    source: visits::Source,
) -> Result<Html<String>> {
    let r = report(&s);
    Ok(Html(s.page(l).monitoring_with_visits(&r, source.is_some())))
}
