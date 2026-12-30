use super::*;
use serde_json::Value;
use time::OffsetDateTime;

#[cfg(test)]
mod tests;

/// Explicit app-builder opt-in for a synthetic SQLite dataset. Never
/// enabled by the normal binary or selected by an HTTP request.
#[derive(Clone, Copy)]
pub struct IsolatedSearch;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/admin/users/{id}", axum::routing::delete(remove))
        .route("/api/admin/tools/search-stats", get(search))
        .route("/api/admin/tools/optimize-search", post(optimize))
        .route("/api/admin/stats", get(stats))
}

fn detail(status: Status, message: &str) -> Response {
    (status, Json(json!({"detail":message}))).into_response()
}

async fn remove(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response> {
    if actor.scope().is_some() {
        return Err(Failure::Denied);
    }
    let _guard = s.active_staff_lock(actor, &headers).await?;
    if id == actor.id {
        return Ok(detail(Status::BAD_REQUEST, "不能删除自己"));
    }
    let Some(target) = s.db.user(id).await? else {
        return Ok(detail(Status::NOT_FOUND, "用户不存在"));
    };
    if id == 1 || target.role == rosetta_database::Role::SuperAdmin {
        return Ok(detail(Status::FORBIDDEN, "不能删除超级管理员"));
    }
    if !s.db.disable_and_detach(id, target.version).await? {
        return Err(Failure::UserChanged);
    }
    s.sessions.revoke_user(id);
    s.changed();
    tracing::info!(actor = actor.id, target = id, "admin.user.deactivated");
    Ok(Json(json!({"success":true,"message":"用户已删除"})).into_response())
}

async fn search(State(s): State<App>, _: Staff) -> Result<Json<Value>> {
    let mut result = s.db.search_stats().await?;
    result.avg_excerpt_length = performance::round2(result.avg_excerpt_length);
    result.avg_slug_length = performance::round2(result.avg_slug_length);
    let mut recommendations = Vec::new();
    for (kind, count, message) in [
        ("excerpt", result.posts_without_excerpt, "缺少摘要"),
        ("slug", result.posts_without_slug, "缺少 slug"),
        ("tags", result.posts_without_tags, "未设置标签"),
    ] {
        if count > 0 {
            recommendations.push(
                json!({"type":kind,"count":count,"message":format!("有 {count} 篇文章{message}")}),
            );
        }
    }
    let mut value = json!(result);
    value["recommendations"] = json!(recommendations);
    Ok(Json(value))
}

async fn optimize(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    enabled: Option<Extension<IsolatedSearch>>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(actor, &headers).await?;
    if enabled.is_none() {
        return Ok(detail(
            Status::SERVICE_UNAVAILABLE,
            "仅支持隔离 SQLite 样本",
        ));
    }
    let (scanned, filled) = s.db.fill_sqlite_excerpts().await?;
    if filled > 0 {
        s.changed();
    }
    tracing::info!(actor = actor.id, scanned, filled, "admin.search.excerpts");
    Ok(Json(json!({"success":true,"scanned_count":scanned,"slug_filled_count":0,"excerpt_filled_count":filled,
        "message":format!("扫描 {scanned} 篇：补 slug 0 篇、补摘要 {filled} 篇")})).into_response())
}

#[derive(Deserialize)]
struct Range {
    range: Option<String>,
}

async fn stats(State(s): State<App>, _: Staff, Query(query): Query<Range>) -> Result<Json<Value>> {
    let days = if query.range.as_deref() == Some("30d") {
        30
    } else {
        7
    };
    let today = OffsetDateTime::now_utc().date();
    let labels: Vec<_> = (0..days)
        .rev()
        .map(|n| (today - time::Duration::days(n as i64)).to_string())
        .collect();
    let dashboard = s.db.dashboard(&labels[0], &labels[days - 1]).await?;
    let mut pv = vec![0; days];
    for metric in s.performance.snapshot() {
        if let Ok(i) = labels.binary_search(&metric.created_at.date().to_string()) {
            pv[i] += 1;
        }
    }
    let mut datasets = vec![
        json!({"key":"pv","values":pv}),
        json!({"key":"uv","values":vec![0;days],"available":false}),
    ];
    for key in ["comments", "posts", "users"] {
        let mut values = vec![0i64; days];
        for (kind, date, count) in &dashboard.daily {
            if kind == key
                && let Ok(i) = labels.binary_search(date)
            {
                values[i] = *count;
            }
        }
        datasets.push(json!({"key":key,"values":values}));
    }
    let mut summary = json!(dashboard.totals);
    summary["total_views_today"] = json!(pv[days - 1]);
    let score = (100.0 - dashboard.db_ms / 5.0).clamp(0.0, 100.0);
    Ok(Json(
        json!({"success":true,"message":"获取仪表盘统计成功","data":{
            "summary":summary,"timeseries":{"labels":labels,"datasets":datasets,"source":"request_ring"},
            "top_articles":dashboard.articles,"active_commenters":dashboard.commenters,
            "system_health":{"cpu_percent":null,"memory_percent":null,"cache_hit_percent":null,
                "db_rtt_ms":performance::round2(dashboard.db_ms),"health_score":score.round() as i64,
                "metric_scores":{"cpu":null,"memory":null,"cache":null,"db":(score*10.0).round()/10.0}}
        }}),
    ))
}
