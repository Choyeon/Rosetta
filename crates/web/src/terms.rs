//! Category and tag management uses ordinary forms so it also works without WASM.

use super::*;
use admin::{alert, management_nav, slug_hint};

#[derive(Default)]
pub struct TermForm<'a> {
    pub values: Option<&'a Term>,
    pub editing: bool,
    pub error: Option<&'a str>,
}

impl Page<'_> {
    pub fn manage_terms(self, kind: Kind, rows: &[TermCount], form: TermForm<'_>) -> String {
        let l = self.lang;
        let title = l.directory_name(kind);
        let index = format!("/admin{}", kind.path());
        let blank = Term::default();
        let term = form.values.unwrap_or(&blank);
        let path = if form.editing {
            format!("{index}/{}/edit", term.slug)
        } else {
            index.clone()
        };
        let (create, edit, empty, delete) = match kind {
            Kind::Category => (
                l.text("新建分类", "Add category", "カテゴリーを追加", "新增分類"),
                l.text("编辑分类", "Edit category", "カテゴリーを編集", "編輯分類"),
                l.text(
                    "还没有分类。",
                    "No categories yet.",
                    "カテゴリーはまだありません。",
                    "還沒有分類。",
                ),
                l.text(
                    "删除分类",
                    "Delete category",
                    "カテゴリーを削除",
                    "刪除分類",
                ),
            ),
            Kind::Tag => (
                l.text("新建标签", "Add tag", "タグを追加", "新增標籤"),
                l.text("编辑标签", "Edit tag", "タグを編集", "編輯標籤"),
                l.text(
                    "还没有标签。",
                    "No tags yet.",
                    "タグはまだありません。",
                    "還沒有標籤。",
                ),
                l.text("删除标签", "Delete tag", "タグを削除", "刪除標籤"),
            ),
        };
        let heading = if form.editing { edit } else { create };
        let save = l.text("保存修改", "Save changes", "変更を保存", "儲存變更");
        let cancel = l.text("取消编辑", "Cancel", "キャンセル", "取消編輯");
        let name = l.text("默认名称", "Default name", "既定の名前", "預設名稱");
        let slug = l.text("网址别名", "URL slug", "スラッグ", "網址別名");
        let translated = l.text("其他语言名称", "Translations", "名前の翻訳", "其他語言名稱");
        let fallback = l.text(
            "留空时显示默认名称。",
            "Leave a translation blank to use the default name.",
            "空欄の場合は既定の名前を表示します。",
            "留空時顯示預設名稱。",
        );
        let warning = l.text(
            "删除后会解除关联，文章会保留。",
            "This removes the association from all posts. The posts will be kept.",
            "記事との関連付けを解除します。記事は残ります。",
            "刪除後會解除關聯，文章會保留。",
        );
        let confirm = l.text("确认删除", "Confirm deletion", "削除を確定", "確認刪除");
        let action = l.text("编辑", "Edit", "編集", "編輯");
        let posts = l.text("文章", "Posts", "記事", "文章");
        let show_translations = form.editing || form.error.is_some();
        let translations = [
            ("name_en", Lang::En, &term.name_en),
            ("name_ja", Lang::Ja, &term.name_ja),
            ("name_zh_hant", Lang::Hant, &term.name_zh_hant),
        ]
        .into_iter()
        .map(|(field, lang, value)| {
            let i = lang as usize;
            view! {
                <label lang=LANGUAGES[i].1>{NAMES[i]}
                    <input name=field value=value.as_str() maxlength="80" pattern="[^<>]*"/>
                </label>
            }
        })
        .collect_view();
        let items = rows
            .iter()
            .map(|row| {
                let term = &row.term;
                let public = format!("{}/{}", kind.path(), term.slug);
                let edit_path = format!("{index}/{}/edit", term.slug);
                view! {
                    <li>
                        <div>
                            <a href=l.path(&public)>{l.term_name(term)}</a>
                            <div class="meta">{term.slug.as_str()}" · "{posts}" "{row.count}</div>
                        </div>
                        <a class="secondary" href=l.path(&edit_path)
                            aria-current=(edit_path == path).then_some("page")>
                            {action}
                        </a>
                    </li>
                }
            })
            .collect_view();
        let content = view! {
            <section class="manager">
                {management_nav(l, kind.path(), None)}
                <div class="row"><h1>{title}<small>{rows.len()}</small></h1></div>
                <div class="term-grid">
                    <div class="term-panel">
                        <form class="sheet" method="post" action=l.path(&path)>
                            <h2>{heading}</h2>
                            <div inner_html=alert(form.error)></div>
                            <label>{name}
                                <input name="name" value=term.name.as_str() maxlength="80" pattern="[^<>]*" required/>
                            </label>
                            <label>{slug}
                                <input name="slug" value=term.slug.as_str() maxlength="96" required
                                    readonly=form.editing autocomplete="off" spellcheck="false"
                                    pattern="[a-z0-9]+(-[a-z0-9]+)*"/>
                                {(!form.editing).then(|| view! { <small>{slug_hint(l)}</small> })}
                            </label>
                            <details class="translations" open=show_translations>
                                <summary>{translated}</summary>
                                <small>{fallback}</small>
                                {translations}
                            </details>
                            <button class="primary" type="submit">{if form.editing { save } else { create }}</button>
                            {form.editing.then(|| view! { <a href=l.path(&index)>{cancel}</a> })}
                        </form>
                        {form.editing.then(|| view! {
                            <details class="remove">
                                <summary>{delete}</summary>
                                <form method="post" action=l.path(&format!("{index}/{}/delete", term.slug))>
                                    <span>{warning}</span>
                                    <button class="danger" type="submit">{confirm}</button>
                                </form>
                            </details>
                        })}
                    </div>
                    {rows.is_empty().then(|| view! { <p class="empty">{empty}</p> })}
                    <ul>{items}</ul>
                </div>
            </section>
        }.to_html();
        self.document(&path, title, Scope::Admin, content)
    }
}
