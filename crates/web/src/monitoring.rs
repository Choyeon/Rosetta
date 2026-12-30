//! Server-rendered view for the bounded process-local monitoring snapshot.
use super::*;
pub mod visits;

pub const PATH: &str = "/admin/tools/monitoring";

#[derive(Default)]
pub struct Latency {
    pub latest_ms: u64,
    pub sample_count: usize,
}

pub struct Window {
    pub requests: usize,
    pub errors: usize,
    pub error_rate: f64,
    pub mean: f64,
    pub p50: u64,
    pub p95: u64,
    pub p99: u64,
}

pub struct Report {
    pub health: String,
    pub total_requests: usize,
    pub today_requests: usize,
    pub average_latency: f64,
    pub latency: Latency,
    pub day: Window,
    pub week: Window,
    pub trend: Vec<(String, usize)>,
}

fn window<'a>(l: Lang, label: &'static str, stats: &'a Window) -> impl IntoView + use<'a> {
    view! {
        <li>
            <strong>{label}</strong>
            <div class="meta">{format!("{} {} · {} {} {}%", l.text("请求", "Requests", "リクエスト", "請求"), stats.requests, l.text("错误", "Errors", "エラー", "錯誤"), stats.errors, stats.error_rate)}</div>
            <div>{format!("{} {} ms · P50 {} ms · P95 {} ms · P99 {} ms", l.text("平均", "Mean", "平均", "平均"), stats.mean, stats.p50, stats.p95, stats.p99)}</div>
        </li>
    }
}

impl Page<'_> {
    pub fn monitoring(self, r: &Report) -> String {
        self.monitoring_with_visits(r, false)
    }

    pub fn monitoring_with_visits(self, r: &Report, show_visits: bool) -> String {
        let l = self.lang;
        let title = l.text("系统监控", "System monitoring", "システム監視", "系統監控");
        let trend = r
            .trend
            .iter()
            .map(|(date, count)| view! { <li><time>{date.as_str()}</time><span>{*count}</span></li> })
            .collect_view();
        let content = view! {
            <section class="manager">
                <nav class="sections" aria-label=l.text("管理工具", "Admin tools", "管理ツール", "管理工具")>
                    <a href=l.path("/admin")>{l.text("文章", "Posts", "記事", "文章")}</a>
                    <a href=l.path(performance::PATH)>{l.text("性能", "Performance", "パフォーマンス", "效能")}</a>
                    <a href=l.path(PATH) aria-current="page">{title}</a>
                    {show_visits.then(|| view! { <a href=l.path(visits::PATH)>{visits::title(l)}</a> })}
                </nav>
                <div class="row"><h1>{title}</h1></div>
                <p class="meta">{l.text(
                    "仅展示当前进程最近 10,000 条请求快照。数据库、缓存、主机资源与历史访客日志未接入。",
                    "Only the latest 10,000 requests in this process are shown. Database, cache, host resources and historical visitor logs are not connected.",
                    "このプロセスの直近 10,000 件だけを表示します。データベース、キャッシュ、ホスト資源、過去の訪問ログは接続していません。",
                    "僅顯示目前程序最近 10,000 筆請求。資料庫、快取、主機資源與歷史訪客記錄尚未接入。"
                )}</p>
                <ul>
                    <li><strong>{l.text("健康状态", "Health", "状態", "健康狀態")}</strong><span>{l.text("降级", "Degraded", "低下", "降級")}</span></li>
                    <li><strong>{l.text("请求总数", "Requests", "リクエスト", "請求總數")}</strong><span>{r.total_requests}</span></li>
                    <li><strong>{l.text("今日请求", "Today", "今日", "今日請求")}</strong><span>{r.today_requests}</span></li>
                    <li><strong>{l.text("平均延迟", "Mean latency", "平均遅延", "平均延遲")}</strong><span>{format!("{} ms", r.average_latency)}</span></li>
                    <li><strong>{l.text("最新样本", "Latest sample", "最新サンプル", "最新樣本")}</strong><span>{format!("{} ms · {}", r.latency.latest_ms, r.latency.sample_count)}</span></li>
                </ul>
                <h2>{l.text("性能窗口", "Performance windows", "性能ウィンドウ", "效能視窗")}</h2>
                <ul>
                    {window(l, l.text("过去 24 小时", "Last 24 hours", "過去 24 時間", "過去 24 小時"), &r.day)}
                    {window(l, l.text("过去 7 天", "Last 7 days", "過去 7 日間", "過去 7 天"), &r.week)}
                </ul>
                <h2>{l.text("请求趋势", "Request trend", "リクエストの推移", "請求趨勢")}</h2>
                <ul>{trend}</ul>
            </section>
        }
        .to_html();
        self.document(PATH, title, Scope::Admin, content)
    }
}
