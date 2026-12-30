use super::*;
use rosetta_database::search_placeholders::{
    LANGS, ListItem, Placeholder, Row, Translations, localized,
};

pub trait Panel: ListItem {
    const PATH: &'static str;
    const ACTIVE: bool = true;
    const BLANK: bool = false;
    fn heading(l: Lang) -> &'static str;
    fn label(&self, l: Lang) -> &str;
    fn inputs(&self, l: Lang) -> String;
    fn state(&self, l: Lang, active: bool) -> &'static str {
        if active {
            l.text("启用", "Enabled", "有効", "啟用")
        } else {
            l.text("停用", "Disabled", "無効", "停用")
        }
    }
}

pub(crate) fn translations<'a>(
    name: &'static str,
    label: &'static str,
    values: &'a Translations,
) -> impl IntoView + use<'a> {
    let lines = LANGS.into_iter().zip(NAMES).map(|(key,title)| view!{
        <label>{title}<input name=format!("{name}.{key}") value=values.get(key).map_or("",String::as_str)/></label>
    }).collect_view();
    view! { <fieldset class="sheet"><legend>{label}</legend>{lines}</fieldset> }
}

impl Panel for Placeholder {
    const PATH: &'static str = "/admin/system/search-placeholders";
    fn heading(l: Lang) -> &'static str {
        l.text(
            "搜索占位符",
            "Search placeholders",
            "検索プレースホルダー",
            "搜尋預留文字",
        )
    }
    fn label(&self, l: Lang) -> &str {
        localized(&self.text, LANGS[l as usize])
    }
    fn inputs(&self, l: Lang) -> String {
        translations(
            "text",
            l.text("提示文本", "Prompt", "ヒント", "提示文字"),
            &self.text,
        )
        .to_html()
    }
}

fn editor<'a, T: Panel>(l: Lang, row: &'a Row<T>) -> impl IntoView + use<'a, T> {
    view! {
        <form method="post" class="sheet" action=l.path(T::PATH)>
            <input type="hidden" name="action" value="save"/>
            {(row.id>0).then(||view!{<input type="hidden" name="id" value=row.id/>})}
            <div class="sheet" inner_html=row.data.inputs(l)></div>
            <label>{l.text("排序（小值优先）","Order (lowest first)","順序（昇順）","排序（小值優先）")}
                <input name="order" type="number" min="0" required value=row.order/>
            </label>
            {T::ACTIVE.then(||view!{<label><input name="is_active" type="checkbox" checked=row.is_active/>{l.text("启用","Enabled","有効","啟用")}</label>})}
            <button type="submit" class="primary">{l.text("保存","Save","保存","儲存")}</button>
        </form>
    }
}

impl Page<'_> {
    pub fn site_list<T: Panel>(self, entries: &[Row<T>], invalid: bool) -> String {
        let l = self.lang;
        let heading = T::heading(l);
        let draft = Row::<T>::default();
        let rows=entries.iter().map(|row|view!{
            <li>
                <details class="note-editor">
                    <summary>"#"{row.id}" · "{row.data.label(l)}" · "{row.data.state(l,row.is_active)}</summary>
                    {editor(l,row)}
                    <details><summary>{l.text("删除","Delete","削除","刪除")}</summary>
                        <form method="post" action=l.path(T::PATH)>
                            <input type="hidden" name="id" value=row.id/>
                            <button class="danger" name="action" value="delete">{l.text("确认删除","Confirm deletion","削除を確定","確認刪除")}</button>
                        </form>
                    </details>
                </details>
            </li>
        }).collect_view();
        let html=view!{
            <section class="manager">
                <div class="row"><h1>{heading}<small>{entries.len()}</small></h1><a href=l.path("/admin")>{l.text("返回后台","Dashboard","管理画面へ","返回後台")}</a></div>
                {invalid.then(||view!{<p role="alert" class="error">{l.text("未保存，请检查必填项和字段格式。","Not saved. Check required fields and formats.","保存できません。必須項目と形式を確認してください。","未儲存，請檢查必填項和欄位格式。")}</p>})}
                <details open=entries.is_empty() class="note-editor">
                    <summary>{l.text("新增","Add new","新規作成","新增")}</summary>
                    {editor(l,&draft)}
                </details>
                <ul>{rows}</ul>
            </section>
        }.to_html();
        self.document(T::PATH, heading, Scope::Admin, html)
    }
}
