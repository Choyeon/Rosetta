use super::*;

pub const ABOUT_EDITOR: &str = "/admin/content/about";
pub const ABOUT_LIMIT: usize = 10_000;

pub(super) fn title(l: Lang) -> &'static str {
    l.text(
        "编辑关于页",
        "Edit About page",
        "紹介ページを編集",
        "編輯關於頁",
    )
}

impl Page<'_> {
    pub fn about_editor(self, text: &str, saved: bool, invalid: bool) -> String {
        let l = self.lang;
        let html = view! {
            <section class="manager">
                <h1>{title(l)}</h1>
                <nav class="post-filters">
                    <a href=l.path("/about")>{l.text("查看关于页","View About page","紹介ページを表示","檢視關於頁")}</a>
                    <a href=l.path(site::SETTINGS)>{site::title(l)}</a>
                </nav>
                <form class="sheet" method="post" action=l.path(ABOUT_EDITOR)>
                    <label for="about-text">{l.text("正文","Page text","本文","內文")}</label>
                    <p class="muted" id="about-help">{l.text(
                        "四种语言共用这段纯文本。清空并保存即可恢复默认内容。最多 10,000 字，不能输入尖括号。",
                        "All languages share this plain text. Save an empty field to restore the default. Limit of 10,000 characters. No angle brackets.",
                        "全言語で同じ本文を表示します。空欄で保存すると既定の内容に戻ります。山括弧を使わず、1万文字以内で入力してください。",
                        "四種語言共用這段純文字。清空並儲存即可還原預設內容。最多 10,000 字，不能輸入尖括號。"
                    )}</p>
                    {invalid.then(|| view! {<p role="alert">{l.text("未保存，请检查长度和特殊字符。","Not saved. Check the length and special characters.","保存できません。文字数と特殊文字をご確認ください。","未儲存，請檢查長度和特殊字元。")}</p>})}
                    {saved.then(|| view! {<p role="status">{l.text("已保存","Saved","保存しました","已儲存")}</p>})}
                    <textarea id="about-text" aria-describedby="about-help" rows="14" name="about_page_html" maxlength=ABOUT_LIMIT>{textarea_value(text)}</textarea>
                    <div class="row">
                        <button class="primary" type="submit">{l.text("保存","Save","保存","儲存")}</button>
                        <a href=l.path(ABOUT_EDITOR)>{l.text("恢复上次保存","Revert to saved text","保存済みの本文に戻す","還原上次儲存")}</a>
                    </div>
                </form>
            </section>
        }.to_html();
        self.document(ABOUT_EDITOR, title(l), Scope::Admin, html)
    }
}
