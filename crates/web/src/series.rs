//! Server-rendered public and administrator series pages.

use super::*;
use admin::{alert, management_nav};
use rosetta_database::SeriesBrief;

impl Lang {
    pub fn chapter_series_title(self, book: &SeriesBrief) -> &str {
        let label = self.text(
            &book.title,
            &book.title_en,
            &book.title_ja,
            &book.title_zh_hant,
        );
        if label.is_empty() { &book.title } else { label }
    }
}

pub(super) fn chapter_navigation(l: Lang, book: &SeriesBrief) -> impl IntoView {
    let label = l.text("文章系列", "Article series", "記事シリーズ", "文章系列");
    let previous = l.text("上一章", "Previous chapter", "前の章", "上一章");
    let next = l.text("下一章", "Next chapter", "次の章", "下一章");
    view! {
        <nav class="chapter-navigation" aria-label=label>
            <a class="chapter-index" href=l.path(&format!("/series/{}",book.slug))>
                <span>{label}" · "{book.position}" / "{book.post_count}</span>
                <bdi>{l.chapter_series_title(book)}</bdi>
            </a>
            {book.prev.as_ref().map(|p| view! {
                <a href=l.path(&article_path(&p.slug))>
                    <span>"← "{previous}</span><bdi>{p.title.as_str()}</bdi>
                </a>
            })}
            {book.next.as_ref().map(|p| view! {
                <a class="next-chapter" href=l.path(&article_path(&p.slug))>
                    <span>{next}" →"</span><bdi>{p.title.as_str()}</bdi>
                </a>
            })}
        </nav>
    }
}

pub struct SeriesForm<'a> {
    pub selected: Option<&'a Series>,
    pub error: Option<&'a str>,
    pub submitted: Option<&'a rosetta_database::SeriesInput>,
}

pub(super) fn title(l: Lang, series: &Series) -> &str {
    let value = l.text(
        &series.title,
        &series.title_en,
        &series.title_ja,
        &series.title_zh_hant,
    );
    if value.is_empty() {
        &series.title
    } else {
        value
    }
}

fn description(l: Lang, series: &Series) -> Option<&str> {
    let value = l.text(
        series.description.as_deref().unwrap_or(""),
        series.description_en.as_deref().unwrap_or(""),
        series.description_ja.as_deref().unwrap_or(""),
        series.description_zh_hant.as_deref().unwrap_or(""),
    );
    (!value.is_empty())
        .then_some(value)
        .or(series.description.as_deref())
}

impl Page<'_> {
    pub fn series_index(self, rows: &[SeriesCount]) -> String {
        let l = self.lang;
        let heading = l.text("文章系列", "Article series", "記事シリーズ", "文章系列");
        let empty = l.text(
            "这里暂时没有系列。",
            "No series yet.",
            "シリーズはまだありません。",
            "這裡暫時沒有系列。",
        );
        let items = rows.iter().map(|row| {
            let series = &row.series;
            let href = l.path(&format!("/series/{}", series.slug));
            view! { <li class="series-card">
                {series.cover_image.as_ref().map(|src| view! { <img src=src.clone() alt=title(l,series) loading="lazy"/> })}
                <div><h2><a href=href>{title(l,series)}</a></h2>
                    {description(l,series).map(|value| view! { <p>{value}</p> })}
                    <small>{row.post_count} {l.text(" 篇文章", " posts", " 記事", " 篇文章")}</small>
                </div>
            </li> }
        }).collect_view();
        let content = view! { <section class="index series-index"><h1>{heading}</h1>
            {rows.is_empty().then(|| view! { <p class="muted">{empty}</p> })}
            <ul class="series-grid">{items}</ul>
        </section> }
        .to_html();
        self.document("/series", heading, Scope::Public, content)
    }

    pub fn series_detail(self, series: &Series, posts: &[SeriesChapter]) -> String {
        let l = self.lang;
        let name = title(l, series);
        let heading = format!(
            "{} · {}",
            l.text("系列", "Series", "シリーズ", "系列"),
            name
        );
        let chapters = posts
            .iter()
            .enumerate()
            .map(|(index, post)| {
                view! { <li><span class="chapter-number">{index + 1}</span>
                    <a href=l.path(&article_path(&post.slug))><bdi>{post.title.as_str()}</bdi></a>
                    <small>{post.published_at.get(..10).unwrap_or_default()}</small>
                </li> }
            })
            .collect_view();
        let content = view! { <section class="index series-detail">
            <a class="back" href=l.path("/series")>"← "{l.text("全部系列", "All series", "全シリーズ", "全部系列")}</a>
            <h1>{name}</h1>
            {description(l,series).map(|value| view! { <p class="lead">{value}</p> })}
            {series.cover_image.as_ref().map(|src|view!{<img class="series-cover" src=src.clone() alt=""/>})}
            <h2>{l.text("系列目录","Chapters","目次","系列目錄")}" · "{posts.len()}</h2>
            {posts.is_empty().then(||view!{<p>{l.text("本系列暂无已发布文章。","No published chapters yet.","公開済みの記事はありません。","本系列暫無已發佈文章。")}</p>})}
            <ol class="chapters">{chapters}</ol>
        </section> }.to_html();
        self.document(
            &format!("/series/{}", series.slug),
            &heading,
            Scope::Public,
            content,
        )
    }

    pub fn manage_series(self, rows: &[SeriesCount], form: SeriesForm<'_>) -> String {
        let l = self.lang;
        let selected = form.selected;
        let title_text = l.text("系列管理", "Series", "シリーズ管理", "系列管理");
        let create = l.text("新建系列", "Add series", "シリーズを追加", "新增系列");
        let editing = selected.is_some();
        let action = selected.map_or_else(
            || "/admin/content/series".to_owned(),
            |s| format!("/admin/content/series/{}/edit", s.id),
        );
        let submitted = form.submitted;
        macro_rules! field {
            ($key:ident, $fallback:expr) => {
                submitted
                    .map(|v| &v.$key)
                    .or_else(|| selected.map(|s| &s.$key))
                    .map_or($fallback, |s| s.as_str())
            };
        }
        macro_rules! optional {
            ($key:ident) => {
                submitted
                    .map(|v| &v.$key)
                    .or_else(|| selected.map(|s| &s.$key))
                    .and_then(|v| v.as_deref())
                    .unwrap_or_default()
            };
        }
        let name = field!(title, "");
        let name_en = field!(title_en, "");
        let name_ja = field!(title_ja, "");
        let name_hant = field!(title_zh_hant, "");
        let slug = field!(slug, "");
        let desc = optional!(description);
        let desc_en = optional!(description_en);
        let desc_ja = optional!(description_ja);
        let desc_hant = optional!(description_zh_hant);
        let cover = optional!(cover_image);
        let order = submitted
            .map(|v| v.sort_order)
            .or_else(|| selected.map(|s| s.sort_order))
            .unwrap_or(0);
        let active = submitted
            .map(|v| v.is_active)
            .unwrap_or_else(|| selected.is_none_or(|s| s.is_active));
        let rows_html = rows.iter().map(|row| {
            let s = &row.series;
            view! { <li><div>
                {if s.is_active {view!{<a href=l.path(&format!("/series/{}",s.slug))>{title(l,s)}</a>}.into_any()}else{view!{<strong>{title(l,s)}" · "{l.text("已停用","Inactive","無効","已停用")}</strong>}.into_any()}}
                <div class="meta">{s.slug.as_str()}" · "{row.post_count}</div></div>
                <div class="row-actions"><a class="secondary" href=l.path(&format!("/admin/content/series/{}/edit",s.id))>{l.text("编辑","Edit","編集","編輯")}</a>
                <form method="post" action=l.path(&format!("/admin/content/series/{}/toggle",s.id))><button class="secondary" type="submit">{if s.is_active { l.text("停用","Disable","無効化","停用") } else { l.text("启用","Enable","有効化","啟用") }}</button></form>
                <form method="post" action=l.path(&format!("/admin/content/series/{}/delete",s.id))><button class="danger" type="submit">{l.text("删除","Delete","削除","刪除")}</button></form></div>
            </li> }
        }).collect_view();
        let content = view! { <section class="manager">
            {management_nav(l, "/series", None)}
            <div class="row"><h1>{title_text}</h1></div>
            <div class="term-grid"><div class="term-panel"><form class="sheet" method="post" action=l.path(&action)>
                <h2>{if editing { l.text("编辑系列","Edit series","シリーズを編集","編輯系列") } else { create }}</h2>
                <div inner_html=alert(form.error)></div>
                <label>{l.text("中文标题","Default title","既定のタイトル","中文標題")}<input name="title" value=name maxlength="200" required/></label>
                <label>English<input name="title_en" value=name_en maxlength="200"/></label>
                <label>日本語<input name="title_ja" value=name_ja maxlength="200"/></label>
                <label>繁體中文<input name="title_zh_hant" value=name_hant maxlength="200"/></label>
                <label>{l.text("网址别名","URL slug","スラッグ","網址別名")}<input name="slug" value=slug maxlength="100" required/></label>
                <label>{l.text("描述","Description","説明","描述")}<textarea name="description" maxlength="5000" rows="3">{desc}</textarea></label>
                <label>"Description (English)"<textarea name="description_en" maxlength="5000" rows="3">{desc_en}</textarea></label>
                <label>"説明（日本語）"<textarea name="description_ja" maxlength="5000" rows="3">{desc_ja}</textarea></label>
                <label>"描述（繁體中文）"<textarea name="description_zh_hant" maxlength="5000" rows="3">{desc_hant}</textarea></label>
                <label>{l.text("封面地址","Cover URL","カバー URL","封面網址")}<input name="cover_image" value=cover maxlength="500"/></label>
                <label>{l.text("排序","Order","順序","排序")}<input name="sort_order" type="number" min="0" value=order/></label>
                <label><input type="checkbox" name="is_active" value="1" checked=active/>{l.text("启用","Active","有効","啟用")}</label>
                <button class="primary" type="submit">{if editing { l.text("保存修改","Save","保存","儲存") } else { create }}</button>
                {editing.then(|| view! { <a href=l.path("/admin/content/series")>{l.text("取消编辑","Cancel","キャンセル","取消編輯")}</a> })}
            </form></div><ul>{rows_html}</ul></div>
        </section> }.to_html();
        self.document("/admin/content/series", title_text, Scope::Admin, content)
    }
}
