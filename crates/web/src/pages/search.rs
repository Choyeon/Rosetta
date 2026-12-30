use super::*;

pub struct Search<'a> {
    pub keyword: &'a str,
    pub category: Option<&'a str>,
    pub tag: Option<&'a str>,
    pub categories: Vec<TermCount>,
    pub tags: Vec<TermCount>,
    pub hint: Option<&'a str>,
    pub active: bool,
    pub posts: &'a [Post],
    pub total: usize,
    pub scanned: usize,
    pub current: String,
    pub previous: Option<String>,
    pub next: Option<String>,
    pub newer: Option<String>,
    pub older: Option<String>,
}

impl Page<'_> {
    pub fn search(self, input: Option<Search<'_>>) -> String {
        let l = self.lang;
        let title = l.text("搜索文章", "Search posts", "記事を検索", "搜尋文章");
        let Some(q) = input else {
            let html = view! {<section class="sheet"><h1>{title}</h1><p>{l.text("本站已关闭搜索。","Search is disabled.","検索は無効です。","本站已關閉搜尋。")}</p></section>}.to_html();
            return self.document("/search", title, Scope::Preview, html);
        };
        let options = |rows: &[TermCount], selected: Option<&str>| {
            rows.iter()
                .map(|r| {
                    let slug = r.term.slug.clone();
                    let name = l.term_name(&r.term).to_owned();
                    let current = selected == Some(slug.as_str());
                    view! {<option value=slug selected=current>{name}</option>}
                })
                .collect_view()
        };
        let subtitle = l.text(
            "搜索已发布文章的标题和摘要",
            "Search published titles and excerpts",
            "公開記事のタイトルと概要を検索",
            "搜尋已發佈文章的標題與摘要",
        );
        let html = view! {
            <section class="index">
                <h1>{title}</h1>
                <form method="get" class="sheet" action=l.path("/search") role="search">
                    <label>{subtitle}<input type="search" name="q" maxlength="120" value=q.keyword placeholder=q.hint.unwrap_or(subtitle)/></label>
                    <label>{l.text("分类","Category","カテゴリー","分類")}
                        <select name="category"><option value="">{l.text("全部分类","All categories","すべてのカテゴリー","全部分類")}</option>
                        {options(&q.categories,q.category)}</select>
                    </label>
                    <label>{l.text("标签","Tag","タグ","標籤")}
                        <select name="tag"><option value="">{l.text("全部标签","All tags","すべてのタグ","全部標籤")}</option>
                        {options(&q.tags,q.tag)}</select>
                    </label>
                    <button class="primary">{l.text("搜索","Search","検索","搜尋")}</button>
                    <a href=l.path("/search")>{l.text("清空","Clear","クリア","清除")}</a>
                </form>
                {q.active.then(|| view! {
                    <p role="status">{l.text("本组匹配数 / 检索数","Matches / posts checked in this group","この範囲の該当数 / 検索対象数","本組符合數 / 檢索數")}" "{q.total}" / "{q.scanned}</p>
                    {q.posts.is_empty().then(|| view! {<p>{l.text("没有匹配的文章。","No matching posts.","該当する記事はありません。","沒有符合的文章。")}</p>})}
                    {(!q.posts.is_empty()).then(||view!{<div inner_html=public::cards(l,q.posts,false)></div>})}
                    <nav class="pager">
                        {q.previous.map(|p|view!{<a rel="prev" href=l.path(&p)>{l.text("上一页","Previous","前へ","上一頁")}</a>})}
                        {q.next.map(|p|view!{<a rel="next" href=l.path(&p)>{l.text("下一页","Next","次へ","下一頁")}</a>})}
                        {q.newer.map(|p|view!{<a href=l.path(&p)>{l.text("搜索上一组","Search previous group","前の範囲を検索","搜尋上一組")}</a>})}
                        {q.older.map(|p|view!{<a href=l.path(&p)>{l.text("继续搜索更早文章","Search older posts","続けて過去の記事を検索","繼續搜尋更早文章")}</a>})}
                    </nav>
                })}
            </section>
        }.to_html();
        self.document_with_links("/search", title, Scope::Preview, html, None, &q.current)
    }
}
