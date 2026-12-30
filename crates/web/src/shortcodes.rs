//! Script-free shortcode management. All template and preview text is displayed as source.
use super::*;

pub const PATH: &str = "/admin/system/shortcodes";
pub const SAVE: &str = "/admin/system/shortcodes/register";
pub const REMOVE: &str = "/admin/system/shortcodes/remove";

#[derive(Default)]
pub struct Entry<'a> {
    pub tag: &'a str,
    pub description: &'a str,
    pub replacement: &'a str,
}

#[derive(Default)]
pub struct Editor<'a> {
    pub draft: Entry<'a>,
    pub input: &'a str,
    pub result: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub(super) fn tools(l: Lang, path: &str) -> impl IntoView {
    view! {
        <nav class="sections" aria-label=l.text("管理工具","Admin tools","管理ツール","管理工具")>
            <a href=l.path("/admin")>{l.text("文章","Posts","記事","文章")}</a>
            <a href=l.path(PATH) aria-current=(path==PATH).then_some("page")>{l.text("短代码","Shortcodes","ショートコード","短代碼")}</a>
            <a href=l.path(performance::PATH) aria-current=(path==performance::PATH).then_some("page")>{l.text("性能","Performance","パフォーマンス","效能")}</a>
        </nav>
    }
}

fn editor<'a>(l: Lang, row: &'a Entry<'a>, existing: bool) -> impl IntoView + use<'a> {
    view! {
        <form method="post" class="sheet" action=l.path(SAVE)>
            <label>{l.text("标签名","Tag","タグ名","標籤名")}
                <input name="tag" required maxlength="50" readonly=existing value=row.tag placeholder="notice"/>
            </label>
            <label>{l.text("模板","Template","テンプレート","範本")}
                <textarea name="replacement" maxlength="50000" rows="3"
                    placeholder="<strong>{content}</strong>">{textarea_value(row.replacement)}</textarea>
            </label>
            <label>{l.text("说明","Description","説明","說明")}
                <input name="description" maxlength="200" value=row.description/>
            </label>
            <button class="primary" type="submit">{l.text("保存模板","Save template","保存","儲存範本")}</button>
        </form>
    }
}

impl Page<'_> {
    pub fn shortcodes(self, entries: &[Entry<'_>], state: &Editor<'_>) -> String {
        let l = self.lang;
        let title = l.text("短代码", "Shortcodes", "ショートコード", "短代碼");
        let expanded = !state.draft.tag.is_empty() || entries.is_empty();
        let rows = entries.iter().map(|row| view! {
            <li>
                <details class="note-editor">
                    <summary><code>{format!("[{}]",row.tag)}</code>{" · "}{l.text("编辑","Edit","編集","編輯")}</summary>
                    {editor(l,row,true)}
                    <details class="remove">
                        <summary>{l.text("注销","Remove","登録解除","註銷")}</summary>
                        <form method="post" action=l.path(REMOVE)>
                            <input type="hidden" name="tag" value=row.tag/>
                            <button class="danger" type="submit">{l.text("确认注销","Confirm removal","登録解除を確定","確認註銷")}</button>
                        </form>
                    </details>
                </details>
                <small>{row.description}</small>
            </li>
        }).collect_view();
        let content = view! {
            <section class="manager">
                {tools(l,PATH)}
                <div class="row"><h1>{title}<small>{entries.len()}</small></h1></div>
                {state.error.map(|e|view!{<p role="alert" class="error">{e}</p>})}
                <p>{l.text(
                    "用 {content} 插入正文，用 {name} 插入同名属性。变量只能放在文本中。保存同名标签会替换原模板。",
                    "Use {content} for the body and {name} for a named attribute. Place variables in text only. Saving an existing tag replaces its template.",
                    "本文には {content}、属性には {name} を使います。変数はテキスト内だけで使えます。同名のタグは上書きされます。",
                    "用 {content} 插入內文，用 {name} 插入同名屬性。變數只能放在文字中。儲存同名標籤會取代原範本。"
                )}</p>
                <ul>{rows}</ul>
                <details open=expanded class="note-editor">
                    <summary>{l.text("注册模板","Register template","テンプレートを登録","註冊範本")}</summary>
                    {editor(l,&state.draft,false)}
                </details>
                <h2>{l.text("预览","Preview","プレビュー","預覽")}</h2>
                <form method="post" action=l.path(PATH) class="sheet">
                    <label>{l.text("短代码正文","Source","入力","短代碼原文")}
                        <textarea name="content" rows="4" maxlength="200000"
                            placeholder="[notice]…[/notice]">{textarea_value(state.input)}</textarea>
                    </label>
                    <button type="submit" class="secondary">{l.text("渲染预览","Render preview","表示を確認","渲染預覽")}</button>
                    {state.result.map(|value| view! {
                        <label>{l.text("输出 HTML","HTML output","出力 HTML","輸出 HTML")}
                            <textarea readonly rows="5">{textarea_value(value)}</textarea>
                            <small>{format!("{} → {}",state.input.chars().count(),value.chars().count())}</small>
                        </label>
                    })}
                </form>
            </section>
        }.to_html();
        self.document(PATH, title, Scope::Admin, content)
    }
}
