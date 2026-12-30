use super::*;

pub const PATH: &str = "/admin/tools/audit-logs";
pub struct Row {
    pub id: u64,
    pub actor: String,
    pub action: &'static str,
    pub resource: &'static str,
    pub created_at: String,
    pub status: &'static str,
    pub detail: String,
}
pub struct Report {
    pub rows: Vec<Row>,
    pub total: usize,
    pub page: usize,
    pub pages: usize,
    pub size: usize,
    pub prev: Option<String>,
    pub next: Option<String>,
    pub csv: String,
    pub json: String,
    pub user: String,
    pub action: String,
    pub resource: String,
    pub status: String,
    pub q: String,
    pub from: String,
    pub to: String,
}

impl Page<'_> {
    pub fn audit_logs(self, r: &Report, deleted: Option<usize>) -> String {
        let l = self.lang;
        let title = l.text("操作日志", "Audit logs", "操作ログ", "操作日誌");
        let rows = r
            .rows
            .iter()
            .map(|row| {
                let status = if row.status == "success" {
                    l.text("成功", "Success", "成功", "成功")
                } else {
                    l.text("失败", "Failed", "失敗", "失敗")
                };
                view! {
                    <li>
                        <details>
                            <summary>
                                <time>{row.created_at.as_str()}</time>" · "{row.actor.as_str()}" · "
                                <strong>{row.action}" / "{row.resource}</strong>" · "{status}
                            </summary>
                            <p class="meta">"#"{row.id}</p>
                            <pre>{row.detail.as_str()}</pre>
                        </details>
                    </li>
                }
            })
            .collect_view();
        let content=view!{
            <section class="manager">
                {admin_tools::nav(l)}
                <h1>{title}</h1>
                <p class="meta">{l.text(
                    "仅保留本实例最近 10,000 条工具演练记录。导出当前筛选中最新的 1,000 条。",
                    "This instance keeps the last 10,000 tool events. Downloads include up to 1,000 recent matches.",
                    "このインスタンスの操作履歴を直近 10,000 件まで保持し、検索結果を新しい順に最大 1,000 件出力します。",
                    "僅保留此實例最近 10,000 筆工具演練記錄。匯出目前篩選中最新的 1,000 筆。")}</p>
                {deleted.map(|n|view!{<p role="status">{l.text("已清理","Removed","削除済み","已清除")}" "{n}</p>})}
                <form method="get" action=l.path(PATH)>
                    <label>{l.text("用户 ID","User ID","ユーザー ID","使用者 ID")}<input type="number" name="user_id" min="1" value=r.user.as_str()/></label>
                    <label>{l.text("操作","Action","操作","操作")}<input name="action" value=r.action.as_str() placeholder="flush / upgrade / delete"/></label>
                    <label>{l.text("资源类型","Resource","リソース","資源類型")}<input name="resource_type" value=r.resource.as_str()/></label>
                    <label>{l.text("状态","Status","状態","狀態")}
                        <select name="status">
                            <option value="" selected=r.status.is_empty()>{l.text("全部","Any","すべて","全部")}</option>
                            <option value="success" selected=r.status=="success">{l.text("成功","Success","成功","成功")}</option>
                            <option value="failed" selected=r.status=="failed">{l.text("失败","Failed","失敗","失敗")}</option>
                        </select>
                    </label>
                    <label>{l.text("关键词","Keyword","キーワード","關鍵字")}<input name="q" value=r.q.as_str()/></label>
                    <label>{l.text("开始日期","From","開始日","開始日期")}<input type="date" name="from" value=r.from.as_str()/></label>
                    <label>{l.text("结束日期","Through","終了日","結束日期")}<input type="date" name="to" value=r.to.as_str()/></label>
                    <label>{l.text("每页","Per page","件数","每頁")}<input type="number" name="page_size" min="1" max="200" required value=r.size.to_string()/></label>
                    <button>{l.text("筛选","Filter","絞り込む","篩選")}</button>
                    <a href=l.path(PATH)>{l.text("重置","Reset","リセット","重設")}</a>
                </form>
                <div class="row">
                    <strong>{l.text("匹配记录","Matches","該当件数","符合記錄")}" "{r.total}</strong>
                    <a download href=r.csv.as_str()>"CSV"</a>
                    <a download href=r.json.as_str()>"JSON"</a>
                </div>
                {r.rows.is_empty().then(||view!{<p>{l.text("暂无匹配日志","No matching entries","該当するログはありません","尚無符合的日誌")}</p>})}
                <ul>{rows}</ul>
                <nav class="sections">
                    {r.prev.as_deref().map(|url|view!{<a rel="prev" href=url>{l.text("上一页","Previous","前へ","上一頁")}</a>})}
                    {(r.pages>0).then(||format!("{} / {}",r.page,r.pages))}
                    {r.next.as_deref().map(|url|view!{<a rel="next" href=url>{l.text("下一页","Next","次へ","下一頁")}</a>})}
                </nav>
                <details>
                    <summary>{l.text("清理旧日志","Remove old entries","古いログを削除","清理舊日誌")}</summary>
                    <form method="post" action=l.path(PATH)>
                        <label>{l.text("保留天数（所有记录）","Days to retain across all entries","全件の保存日数","保留天數（所有記錄）")}
                            <select name="days">
                                {[7,30,90,180,365].into_iter().map(|n|view!{<option value=n.to_string() selected=n==90>{n}</option>}).collect_view()}
                            </select>
                        </label>
                        <label>{l.text("输入「清理日志」确认","Type 清理日志 to confirm","「清理日志」を入力して確認","輸入「清理日志」確認")}
                            <input name="confirm" required pattern="清理日志"/>
                        </label>
                        <button>{l.text("清理","Remove","削除","清除")}</button>
                    </form>
                </details>
            </section>
        }.to_html();
        self.document(PATH, title, Scope::Admin, content)
    }
}
