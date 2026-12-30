use super::*;
use std::collections::BTreeMap;
pub const PATH: &str = "/admin/tools/import-export";
pub fn title(l: Lang) -> &'static str {
    l.text(
        "导入导出",
        "Import and export",
        "インポートとエクスポート",
        "匯入匯出",
    )
}
pub enum Notice {
    Done(usize, usize),
    Invalid,
    Conflict,
    Size,
}

fn dates(l: Lang) -> impl IntoView {
    view! {
        <label>{l.text("创建日期从","Created from","作成開始日","建立日期從")}<input type="date" name="from"/></label>
        <label>{l.text("至","Through","終了日","至")}<input type="date" name="to"/></label>
    }
}
fn transfer(
    l: Lang,
    action: &'static str,
    label: &'static str,
    replace: Option<&'static str>,
) -> impl IntoView {
    let path = format!("{}?action={action}", l.path(PATH));
    let accept = if action == "markdown" {
        ".md,.markdown"
    } else {
        ".zip"
    };
    let overwrite=replace.map(|query|view!{
        <button type="submit" formaction=format!("{path}&{query}")>{l.text("覆盖同名项","Overwrite matching slugs","同じスラッグを上書き","覆寫同名項")}</button>
    });
    view! {
        <form method="post" action=path enctype="multipart/form-data">
            <label>{label}<input type="file" name="file" accept=accept required/></label>
            <label><input type="checkbox" name="confirm" value="yes" required/>{l.text("确认将所选文件写入本站","Confirm writing this file to the site","サイトへの書き込みを確認","確認將所選檔案寫入本站")}</label>
            <button type="submit">{if action=="markdown"{l.text("保存为草稿","Save as draft","下書きに保存","儲存為草稿")}else{l.text("跳过同名项","Skip matching slugs","同じスラッグをスキップ","略過同名項")}}</button>
            {overwrite}
        </form>
    }
}
impl Page<'_> {
    pub fn import_export(
        self,
        counts: BTreeMap<&'static str, i64>,
        notice: Option<Notice>,
    ) -> String {
        let l = self.lang;
        let heading = title(l);
        let message = notice.map(|n| {
            let (role, text) = match n {
                Notice::Done(n, skipped) => (
                    "status",
                    format!(
                        "{} {n} · {} {skipped}",
                        l.text("已写入", "Written", "書き込み済み", "已寫入"),
                        l.text("跳过", "Skipped", "スキップ", "略過")
                    ),
                ),
                Notice::Invalid => (
                    "alert",
                    l.text(
                        "请确认操作并检查文件格式和内容。",
                        "Confirm the action and check the file contents and format.",
                        "確認欄とファイルの形式・内容を確認してください。",
                        "請確認操作並檢查檔案格式和內容。",
                    )
                    .into(),
                ),
                Notice::Conflict => (
                    "alert",
                    l.text(
                        "未写入，请检查文章状态、分类标签或 Markdown 文件头。",
                        "No changes saved. Check post status, taxonomy and Markdown frontmatter.",
                        "保存されませんでした。記事の状態、分類、ヘッダーを確認してください。",
                        "未寫入，請檢查文章狀態、分類標籤或 Markdown 檔案標頭。",
                    )
                    .into(),
                ),
                Notice::Size => (
                    "alert",
                    l.text(
                        "文件超过限制。",
                        "File exceeds the limit.",
                        "上限を超えています。",
                        "檔案超過限制。",
                    )
                    .into(),
                ),
            };
            view! {<p role=role>{text}</p>}
        });
        let total = counts.values().sum::<i64>();
        let rows = counts
            .into_iter()
            .map(|(key, count)| view! {<li><code>{key}</code>" · "{count}</li>})
            .collect_view();
        let content = view! {
            <section class="manager">
                {admin_tools::nav(l)}
                <h1>{heading}</h1>{message}
                <p class="meta">{l.text("ZIP 压缩前后各限 20 MiB，每类最多 2,000 条。Markdown 限 1 MiB，使用 UTF-8。","ZIP limit 20 MiB before and after compression, 2,000 rows per model. UTF-8 Markdown up to 1 MiB.","ZIP は圧縮前後とも 20 MiB、各種 2,000 件まで。UTF-8 Markdown は 1 MiB まで。","ZIP 壓縮前後各限 20 MiB，每類最多 2,000 筆。Markdown 限 1 MiB，使用 UTF-8。")}</p>
                <h2>{l.text("导出文章","Export posts","記事のエクスポート","匯出文章")}</h2>
                <form method="get" action="/api/admin/export/posts">
                    {dates(l)}
                    <label>{l.text("范围","Scope","対象","範圍")}<select name="include_drafts">
                        <option value="false">{l.text("仅已发布","Published only","公開済みのみ","僅已發佈")}</option>
                        <option value="true">{l.text("包含独立草稿","Include standalone drafts","単独の下書きを含める","包含獨立草稿")}</option>
                    </select></label>
                    <label>{l.text("正文","Body","本文","內文")}<select name="include_content">
                        <option value="true">{l.text("包含正文","Include text","本文を含める","包含內文")}</option>
                        <option value="false">{l.text("仅元数据，不能回导","Metadata only, cannot be imported","メタデータのみ、再取込不可","僅中繼資料，無法匯回")}</option>
                    </select></label>
                    <button>"JSON ZIP"</button>
                </form>
                <form method="get" action="/api/admin/export/markdown">
                    {dates(l)}
                    <label>{l.text("分类标签语言","Taxonomy language","分類の言語","分類標籤語言")}<select name="lang">
                        <option value="zh">"简体中文"</option><option value="en">"English"</option>
                        <option value="ja">"日本語"</option><option value="zh_Hant">"繁體中文"</option>
                    </select></label>
                    <button>{l.text("已发布文章 Markdown ZIP","Published posts as Markdown ZIP","公開記事の Markdown ZIP","已發佈文章 Markdown ZIP")}</button>
                </form>
                <h2>{l.text("导入文章","Import posts","記事のインポート","匯入文章")}</h2>
                {transfer(l,"posts","JSON ZIP",Some("skip_existing=false"))}
                {transfer(l,"markdown","Markdown · title / slug",None)}
                <h2>{l.text("内容备份与恢复","Content backup and restore","コンテンツのバックアップと復元","內容備份與還原")}</h2>
                <p>{l.text("仅可恢复文章、独立草稿、分类和标签。其余模型只有清单或计数。请另行保留站点配置、账号和媒体。","Only posts, standalone drafts, categories and tags can be restored. Other models have IDs or counts only. Keep separate copies of settings, accounts and media.","復元できるのは記事、単独の下書き、カテゴリー、タグだけです。他は ID または件数のみです。設定、アカウント、メディアは別途保管してください。","僅可還原文章、獨立草稿、分類和標籤。其他模型只有清單或計數。請另行保留網站設定、帳號和媒體。")}</p>
                <details><summary>{l.text("记录总数","Total records","合計件数","記錄總數")}" · "{total}</summary><ul>{rows}</ul></details>
                <a href="/api/admin/backup/full">{l.text("下载内容备份","Download content backup","バックアップをダウンロード","下載內容備份")}</a>
                {transfer(l,"restore",l.text("恢复 ZIP","Restore ZIP","ZIP から復元","還原 ZIP"),Some("strategy=overwrite"))}
            </section>
        };
        self.document(PATH, heading, Scope::Admin, content.to_html())
    }
}
