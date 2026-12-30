//! Staff-only view of explicitly injected visit history.
use super::*;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

pub const PATH: &str = "/admin/tools/visits";

pub(super) fn title(l: Lang) -> &'static str {
    l.text("访客记录", "Visitor records", "訪問記録", "訪客記錄")
}

pub struct Summary {
    pub today: usize,
    pub yesterday: usize,
    pub week: usize,
    pub month: usize,
    pub unique_ips_today: usize,
    pub growth: f64,
    pub trend: Vec<(String, usize)>,
}

pub struct Listing {
    pub days: u16,
    pub page: usize,
    pub page_size: usize,
    pub kind: String,
    pub ip: String,
    pub path: String,
    pub status: Option<u16>,
    pub total: usize,
    pub bot_total: usize,
    pub unique_ips: usize,
    pub retention_days: u16,
    pub data_since: Option<String>,
    pub summary: Summary,
}

impl Listing {
    pub fn truncated(&self) -> bool {
        self.retention_days > 0 && self.retention_days < self.days
    }
    fn link(&self, l: Lang, page: usize) -> String {
        let encode = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
        let status = self
            .status
            .map_or(String::new(), |s| format!("&status={s}"));
        l.path(&format!(
            "{PATH}?days={}&kind={}&ip={}&path={}{}&page_size={}&page={page}",
            self.days,
            encode(&self.kind),
            encode(&self.ip),
            encode(&self.path),
            status,
            self.page_size
        ))
    }
}

pub struct Row<'a> {
    pub id: u64,
    pub created: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub ip: Option<&'a str>,
    pub status: u16,
    pub ms: u32,
    pub username: Option<&'a str>,
    pub user_id: Option<i64>,
    pub is_bot: Option<bool>,
    pub bot_name: &'a str,
    pub device: &'a str,
    pub os: String,
    pub browser: String,
    pub ua: Option<&'a str>,
    pub cookies: Option<&'a str>,
    pub language: Option<&'a str>,
    pub referer: Option<&'a str>,
}

fn record<'a>(l: Lang, r: &'a Row<'a>) -> impl IntoView + use<'a> {
    let kind = match r.is_bot {
        Some(true) if !r.bot_name.is_empty() => r.bot_name,
        Some(true) => l.text("机器人", "Bot", "ボット", "機器人"),
        Some(false) => l.text("真人", "Human", "人間", "真人"),
        None => l.text("未判定", "Unclassified", "未判定", "未判定"),
    };
    let account = r.username.unwrap_or_else(|| {
        l.text(
            "匿名或未识别",
            "Anonymous or unidentified",
            "匿名または不明",
            "匿名或未識別",
        )
    });
    let device = match r.device {
        "desktop" => l.text("电脑", "Desktop", "パソコン", "電腦"),
        "mobile" => l.text("手机", "Mobile", "スマートフォン", "手機"),
        "tablet" => l.text("平板", "Tablet", "タブレット", "平板"),
        "bot" => l.text("机器人", "Bot", "ボット", "機器人"),
        _ => "—",
    };
    view! {
        <li><div>
            <div><strong>{r.status}{" · "}{r.method}</strong>{" "}<code>{r.path}</code></div>
            <p class="meta"><time datetime=r.created>{r.created}</time>{" · "}{r.ip.unwrap_or("—")}{" · "}{kind}{" · "}{r.ms}{" ms"}</p>
            <details>
                <summary>{l.text("访问详情","Visit details","アクセス詳細","訪問詳情")}{format!(" #{}",r.id)}</summary>
                <dl>
                    <dt>{l.text("访问者","Visitor","訪問者","訪客")}</dt>
                    <dd>{account}{r.user_id.map(|id|format!(" #{id}"))}</dd>
                    <dt>{l.text("设备","Device","端末","裝置")}</dt>
                    <dd>{device}{" · "}{r.os.trim()}{" · "}{r.browser.trim()}</dd>
                    <dt>"User-Agent"</dt><dd>{r.ua.unwrap_or("—")}</dd>
                    <dt>{l.text("来源页","Referrer","参照元","來源頁")}</dt><dd>{r.referer.unwrap_or("—")}</dd>
                    <dt>{l.text("Cookie 名称","Cookie names","Cookie 名","Cookie 名稱")}</dt><dd>{r.cookies.unwrap_or("—")}</dd>
                    <dt>"Accept-Language"</dt><dd>{r.language.unwrap_or("—")}</dd>
                </dl>
            </details>
        </div></li>
    }
}

impl Page<'_> {
    pub fn visits(self, f: &Listing, items: &[Row<'_>]) -> String {
        let l = self.lang;
        let s = &f.summary;
        let title = title(l);
        let counts = [
            (l.text("今日访问", "Today", "今日", "今日訪問"), s.today),
            (
                l.text(
                    "今日独立 IP",
                    "Unique IPs today",
                    "今日のユニーク IP",
                    "今日獨立 IP",
                ),
                s.unique_ips_today,
            ),
            (l.text("昨日", "Yesterday", "昨日", "昨日"), s.yesterday),
            (
                l.text("近 7 天", "Last 7 days", "過去 7 日", "近 7 天"),
                s.week,
            ),
            (
                l.text("近 30 天", "Last 30 days", "過去 30 日", "近 30 天"),
                s.month,
            ),
        ];
        let pages = f.total.div_ceil(f.page_size).max(1);
        let rows = items.iter().map(|r| record(l, r)).collect_view();
        let content=view!{
            <section class="manager">
                <nav class="sections">
                    <a href=l.path(super::PATH)>{l.text("系统监控","System monitoring","システム監視","系統監控")}</a>
                    <a aria-current="page" href=l.path(PATH)>{title}</a>
                </nav>
                <div class="row"><h1>{title}</h1>
                    <a class="secondary" href=f.link(l,f.page)>{l.text("刷新","Refresh","更新","重新整理")}</a>
                </div>
                <p class="meta">{l.text(
                    "仅含合成记录，最多保留 10,000 条。重启后清空，时间为 UTC。","Synthetic records only. Up to 10,000 entries are kept until restart. Times are UTC.",
                    "合成データのみ。再起動まで最大 10,000 件を保持します。時刻は UTC です。","僅含合成記錄，最多保留 10,000 筆。重新啟動後清空，時間為 UTC。")}</p>
                <ul>{counts.into_iter().map(|(label,n)|view!{<li><strong>{label}</strong><span>{n}</span></li>}).collect_view()}</ul>
                <details>
                    <summary>{l.text("七日趋势","Seven-day trend","7 日間の推移","七日趨勢")}</summary>
                    <p>{l.text("较昨日","Change since yesterday","前日比","較昨日")}{format!(" {:+.2}%",s.growth)}</p>
                    <ul>{s.trend.iter().map(|(date,n)|view!{<li><span>{date.as_str()}</span><span>{*n}</span></li>}).collect_view()}</ul>
                </details>
                <h2>{l.text("访问明细","Visit log","アクセス一覧","訪問明細")}</h2>
                <form method="get" class="post-filters" action=l.path(PATH)>
                    <label>{l.text("天数","Days","日数","天數")}
                        <input type="number" name="days" min="1" max="365" required value=f.days.to_string()/></label>
                    <label>{l.text("类型","Type","種類","類型")}
                        <select name="kind">
                            <option value="all" selected=f.kind.eq("all")>{l.text("全部","All","すべて","全部")}</option>
                            <option value="human" selected=f.kind.eq("human")>{l.text("真人","Human","人間","真人")}</option>
                            <option value="bot" selected=f.kind.eq("bot")>{l.text("机器人","Bot","ボット","機器人")}</option>
                        </select>
                    </label>
                    <label>"IP"<input name="ip" maxlength="64" value=f.ip.as_str()/></label>
                    <label>{l.text("路径","Path","パス","路徑")}<input name="path" maxlength="200" value=f.path.as_str()/></label>
                    <label>{l.text("状态码","Status","ステータス","狀態碼")}
                        <input type="number" name="status" min="100" max="599" value=f.status.map(|s|s.to_string())/></label>
                    <label>{l.text("每页条数","Per page","表示件数","每頁筆數")}
                        <input type="number" name="page_size" min="10" max="200" required value=f.page_size.to_string()/></label>
                    <button type="submit">{l.text("筛选","Filter","絞り込む","篩選")}</button>
                    <a href=l.path(PATH)>{l.text("重置","Reset","リセット","重設")}</a>
                </form>
                <p>{l.text("匹配记录","Matches","該当件数","符合記錄")}{" "}{f.total}{" · "}
                    {l.text("所有类型的独立 IP","Unique IPs across types","全種類のユニーク IP","所有類型的獨立 IP")}{" "}{f.unique_ips}
                    {" · "}{l.text("机器人","Bots","ボット","機器人")}{" "}{f.bot_total}</p>
                {f.data_since.as_deref().map(|v|view!{<p class="meta">{l.text("最早记录","Earliest record","最初の記録","最早記錄")}{" "}{v}</p>})}
                {(f.truncated() || (1..30).contains(&f.retention_days)).then(||view!{
                    <p role="status">{l.text("部分时段超出保留天数，统计可能不完整。保留天数","Some totals may be incomplete. Retention in days","一部の集計は保存期間外です。保存日数","部分時段超出保留天數，統計可能不完整。保留天數")}{" "}{f.retention_days}</p>
                })}
                {items.is_empty().then(||view!{<p class="muted">{l.text("没有匹配的记录","No matching visits","該当する記録はありません","沒有符合的記錄")}</p>})}
                <ul>{rows}</ul>
                <div class="pagination">
                    {(f.page>1).then(||view!{<a rel="prev" href=f.link(l,f.page-1)>{l.text("上一页","Previous","前へ","上一頁")}</a>})}
                    <span>{format!("{} / {pages}",f.page)}</span>
                    {(f.page<pages).then(||view!{<a rel="next" href=f.link(l,f.page+1)>{l.text("下一页","Next","次へ","下一頁")}</a>})}
                </div>
            </section>
        }.to_html();
        self.document(PATH, title, Scope::Admin, content)
    }
}
