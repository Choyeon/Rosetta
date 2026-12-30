use super::*;
use rosetta_database::{SeoScores, SitemapCheck};
use site::{SEO, SETTINGS};

fn advice(l: Lang, text: &str) -> &str {
    match text {
        "补充文章标题" => l.text(text, "Add a title", "タイトルを追加", "補充文章標題"),
        "标题长度建议控制在 10–60 字符" => l.text(
            text,
            "Aim for a title of 10–60 characters",
            "タイトルを10〜60文字に調整",
            "標題長度建議為 10–60 字元",
        ),
        "补充文章摘要（excerpt）" => {
            l.text(text, "Add an excerpt", "概要を追加", "補充文章摘要")
        }
        "添加封面图以提升点击率" => {
            l.text(text, "Add a cover image", "カバー画像を追加", "新增封面圖")
        }
        "正文过短，建议不少于 300 字" | "正文偏短，建议不少于 300 字" => l
            .text(
                text,
                "Aim for at least 300 characters",
                "本文を300文字以上に拡充",
                "正文建議至少 300 字",
            ),
        "为文章添加至少一个标签" => l.text(
            text,
            "Add at least one tag",
            "タグを1つ以上追加",
            "為文章新增至少一個標籤",
        ),
        _ => text,
    }
}

fn issue(l: Lang, text: &str) -> String {
    let Some((id, reason)) = text.strip_prefix("文章 #").and_then(|s| s.split_once(' ')) else {
        return text.to_owned();
    };
    let detail = match reason {
        "缺少标题" => l.text(reason, "Missing title", "タイトルなし", "缺少標題"),
        "缺少摘要" => l.text(reason, "Missing excerpt", "概要なし", "缺少摘要"),
        "缺少封面图" => l.text(
            reason,
            "Missing cover image",
            "カバー画像なし",
            "缺少封面圖",
        ),
        _ => reason,
    };
    format!("#{id} · {detail}")
}

impl Page<'_> {
    pub fn seo_report(self, scores: &SeoScores, check: &SitemapCheck, refreshed: bool) -> String {
        let l = self.lang;
        let title = l.text("SEO 工具", "SEO tools", "SEO ツール", "SEO 工具");
        let path = list_path(SEO, scores.page as u32);
        let html=view! {
            <section class="manager"><h1>{title}</h1>
                <nav class="post-filters">
                    <a href=l.path(TRANSLATE)>{translation::title(l)}</a>
                    <a href=l.path(&format!("{SETTINGS}?group=seo"))>{l.text("SEO 设置","SEO settings","SEO 設定","SEO 設定")}</a>
                    <a href="/robots.txt">"robots.txt"</a><a href="/sitemap.xml">"sitemap.xml"</a>
                </nav>
                <section class="sheet">
                    <h2>{l.text("站点地图检查","Sitemap check","サイトマップ検査","網站地圖檢查")}</h2>
                    <p>{if check.ok {l.text("通过","Passed","正常","通過")}else{l.text("发现问题","Issues found","要確認","發現問題")}}" · "{check.url_count}" URLs"</p>
                    {(!check.errors.is_empty()).then(||view! {
                        <details><summary>{l.text("查看问题","Show issues","問題を表示","查看問題")}</summary>
                            <ul>{check.errors.iter().map(|e|view!{<li>{issue(l,e)}</li>}).collect_view()}</ul>
                        </details>
                    })}
                    <form method="post" action=l.path(SEO)>
                        <label><input type="checkbox" name="confirm" value="yes" required/>{l.text("确认清除站点地图缓存","Confirm sitemap cache reset","キャッシュの削除を確認","確認清除網站地圖快取")}</label>
                        <button class="primary">{l.text("清除缓存","Clear cache","キャッシュを削除","清除快取")}</button>
                    </form>
                    {refreshed.then(||view!{<p role="status">{l.text("缓存已清除，下次访问时重新生成。","Cache cleared. The sitemap will rebuild on the next request.","削除しました。次のアクセス時に再生成します。","快取已清除，下次造訪時重新產生。")}</p>})}
                </section>
                <h2>{l.text("文章评分","Post scores","記事のスコア","文章評分")}" · "{scores.total}</h2>
                <p class="muted">{l.text("按分数从低到高排列。当前版本尚不支持文章封面。","Lowest scores first. Post covers are not yet supported.","低い順に表示します。記事のカバー設定は未対応です。","分數由低至高排列。目前版本尚未支援文章封面。")}</p>
                {scores.items.iter().map(|row|view!{
                    <article class="sheet">
                        <h3><a href=l.path(&article_path(&row.slug))>{row.title.as_str()}</a>{format!(" · {}/100",row.score)}</h3>
                        <ul>{row.suggestions.iter().map(|s|view!{<li>{advice(l,s)}</li>}).collect_view()}</ul>
                    </article>
                }).collect_view()}
                <nav class="pagination">
                    {(scores.page>1).then(||view!{<a rel="prev" href=l.path(&list_path(SEO,scores.page as u32-1))>{l.text("上一页","Previous","前へ","上一頁")}</a>})}
                    {(scores.page<scores.total_pages).then(||view!{<a rel="next" href=l.path(&list_path(SEO,scores.page as u32+1))>{l.text("下一页","Next","次へ","下一頁")}</a>})}
                </nav>
            </section>
        }.to_html();
        self.document_with_links(SEO, title, Scope::Admin, html, None, &path)
    }
}
