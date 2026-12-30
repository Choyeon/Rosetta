//! A single snapshot backs the whole report, including the current page of slow requests.
use super::*;

pub const PATH: &str = "/admin/tools/performance";

pub struct Window {
    pub requests: usize,
    pub errors: usize,
    pub error_rate: f64,
    pub mean: f64,
    pub max: u64,
    pub p95: u64,
    pub p99: u64,
    pub slowest: Vec<(String, f64, usize)>,
}

pub struct RequestRow {
    pub route: String,
    pub status: u16,
    pub ms: u64,
    pub time: String,
}

pub struct Report {
    pub day: Window,
    pub week: Window,
    pub rows: Vec<RequestRow>,
    pub total: usize,
    pub status_counts: Vec<(u16, usize)>,
    pub daily: Vec<(String, usize, f64)>,
    pub page: u32,
    pub more: bool,
    pub status: u16,
    pub limit: usize,
    pub cleaned: Option<(usize, usize)>,
}

fn window<'a>(l: Lang, label: &'static str, stats: &'a Window) -> impl IntoView + use<'a> {
    let requests = l.text("请求", "Requests", "リクエスト", "請求");
    let errors = l.text("错误", "Errors", "エラー", "錯誤");
    let mean = l.text("平均", "Mean", "平均", "平均");
    let max = l.text("最长", "Max", "最長", "最長");
    view! {
        <li>
            <div>
                <strong>{label}</strong>
                <div class="meta">{format!("{requests} {} · {errors} {} ({}%)",stats.requests,stats.errors,stats.error_rate)}</div>
                <div>{format!("{mean} {} ms · P95 {} ms · P99 {} ms · {max} {} ms",stats.mean,stats.p95,stats.p99,stats.max)}</div>
                <details>
                    <summary>{l.text("按平均耗时排序","By mean response time","平均応答時間順","依平均耗時排序")}</summary>
                    {stats.slowest.iter().map(|(route,ms,n)|view!{
                        <div><code>{route.as_str()}</code>{format!(" · {ms} ms × {n}")}</div>
                    }).collect_view()}
                </details>
            </div>
        </li>
    }
}

impl Page<'_> {
    pub fn performance(self, r: &Report) -> String {
        let l = self.lang;
        let title = l.text("性能监控", "Performance", "パフォーマンス", "效能監控");
        let all = r.status == 0;
        let counts = r
            .status_counts
            .iter()
            .map(|(code, n)| format!("{code} × {n}"))
            .collect::<Vec<_>>()
            .join(" · ");
        let rows = r.rows.iter().map(|row| view!{
            <li>
                <div>
                    <code>{row.route.as_str()}</code>
                    <div class="meta">{row.status}{" · "}<time datetime=row.time.as_str()>{row.time.as_str()}</time></div>
                </div>
                <strong>{row.ms}{" ms"}</strong>
            </li>
        }).collect_view();
        let path = format!("{PATH}?limit={}&status={}", r.limit, r.status);
        let link = |n| l.path(&list_path(&path, n));
        let content = view! {
            <section class="manager">
                {shortcodes::tools(l,PATH)}
                <div class="row">
                    <h1>{title}</h1>
                    <a class="secondary" href=link(r.page)>{l.text("刷新","Refresh","更新","重新整理")}</a>
                </div>
                <p class="meta">{l.text(
                    "仅统计当前进程最近 10,000 条请求。重启后清空，时间为 UTC。",
                    "The latest 10,000 requests in this process are kept until restart. Times are UTC.",
                    "このプロセスの直近 10,000 件を集計します。再起動で消去されます。時刻は UTC です。",
                    "僅統計目前程序最近 10,000 筆請求。重新啟動後清空，時間為 UTC。"
                )}</p>
                {r.cleaned.map(|(deleted,remaining)|view!{
                    <p role="status">{l.text("已清理","Deleted","削除済み","已清理")}{" "}{deleted}{" · "}
                    {l.text("剩余","Remaining","残り","剩餘")}{" "}{remaining}</p>
                })}
                <ul>
                    {window(l,l.text("过去 24 小时","Last 24 hours","過去 24 時間","過去 24 小時"),&r.day)}
                    {window(l,l.text("过去 7 天","Last 7 days","過去 7 日間","過去 7 天"),&r.week)}
                </ul>
                <h2>{l.text("七天内的慢请求","Slow requests over 7 days","過去 7 日間の遅いリクエスト","七天內的慢請求")}</h2>
                <form method="get" class="post-filters" action=l.path(PATH)>
                    <label>{l.text("状态码","Status","ステータス","狀態碼")}
                        <select name="status">
                            <option value="0" selected=all>{l.text("全部","All","すべて","全部")}</option>
                            {[2u16,3,4,5].into_iter().map(|n| {
                                let selected = n == r.status;
                                view!{<option value=n.to_string() selected=selected>{format!("{n}xx")}</option>}
                            }).collect_view()}
                        </select>
                    </label>
                    <label>{l.text("最多显示","Limit","表示上限","最多顯示")}
                        <input type="number" name="limit" min="1" max="100" value=r.limit.to_string() required/>
                    </label>
                    <button class="secondary" type="submit">{l.text("筛选","Filter","絞り込む","篩選")}</button>
                </form>
                {r.rows.is_empty().then(||view!{<p class="muted">{l.text("没有匹配的请求","No matching requests","該当するリクエストはありません","沒有符合的請求")}</p>})}
                <ul>{rows}</ul>
                <div class="pagination">
                    {(r.page>1).then(||view!{<a rel="prev" href=link(r.page-1)>{l.text("上一页","Previous","前へ","上一頁")}</a>})}
                    {r.more.then(||view!{<a rel="next" href=link(r.page+1)>{l.text("下一页","Next","次へ","下一頁")}</a>})}
                </div>
                <h2>{l.text("存储统计","Storage","保存状況","儲存統計")}{" · "}{r.total}</h2>
                <p class="meta">{counts}</p>
                <ul>{r.daily.iter().map(|(day,count,avg)|view!{
                    <li><time>{day.as_str()}</time><span>{format!("{avg} ms × {count}")}</span></li>
                }).collect_view()}</ul>
                <details class="remove">
                    <summary>{l.text("清理旧记录","Clean up old requests","古い記録を削除","清理舊紀錄")}</summary>
                    <form method="post" action=l.path(PATH)>
                        <label>{l.text("保留天数","Days to keep","保存日数","保留天數")}
                            <input type="number" name="days" min="1" max="365" value="30" required/>
                        </label>
                        <button class="danger" name="confirm" value="delete" type="submit">
                            {l.text("确认删除更早的记录","Delete older records","古い記録の削除を確定","確認刪除更早的紀錄")}
                        </button>
                    </form>
                </details>
            </section>
        }.to_html();
        self.document(PATH, title, Scope::Admin, content)
    }
}
