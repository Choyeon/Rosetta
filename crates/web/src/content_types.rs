//! Native form editor for a typed, ordered JSON field list. All values are text.
use super::*;
use rosetta_database::content_types::{ContentType, Definition};

pub const PATH: &str = "/admin/content/content-types";

fn editor<'a>(
    l: Lang,
    d: &'a Definition,
    prior: Option<&'a ContentType>,
) -> impl IntoView + use<'a> {
    view! {
        <form method="post" action=l.path(PATH) class="sheet">
            <input type="hidden" name="action" value=if prior.is_some(){"update"}else{"create"}/>
            {prior.map(|row|view!{
                <input type="hidden" name="id" value=row.id/>
                <input type="hidden" name="revision" value=row.revision/>
            })}
            <label>{l.text("类型键（创建后固定）","Type key (permanent)","タイプキー（変更不可）","類型鍵（建立後固定）")}
                <input name="key" value=d.key.as_str() readonly=prior.is_some() maxlength="50" required/>
            </label>
            <label>{l.text("显示名称","Display name","表示名","顯示名稱")}
                <input name="name" value=d.name.as_str() required maxlength="128"/>
            </label>
            <label>{l.text("图标名称","Icon name","アイコン名","圖示名稱")}
                <input name="icon" maxlength="64" value=d.icon.as_deref().unwrap_or_default()/>
            </label>
            <label>{l.text("用途说明","Description","説明","用途說明")}
                <textarea name="description" rows="2" maxlength="512">{textarea_value(d.description.as_deref().unwrap_or_default())}</textarea>
            </label>
            <label>{l.text("字段定义（JSON 数组）","Fields (JSON array)","フィールド（JSON 配列）","欄位定義（JSON 陣列）")}
                <textarea name="fields" rows="10" required>{textarea_value(&d.fields_json())}</textarea>
            </label>
            <button class="primary">{l.text("保存","Save","保存","儲存")}</button>
        </form>
    }
}

impl Page<'_> {
    pub fn content_types(self, rows: &[ContentType], status: u16) -> String {
        let l = self.lang;
        let title = l.text("内容类型", "Content types", "コンテンツタイプ", "內容類型");
        let blank = Definition::default();
        let html=view!{
            <section class="sheet">
                <h1>{title}" · "{rows.len()}</h1>
                {(status>=400).then(||view!{
                    <p role="alert">{match status{
                        409=>l.text("类型键重复、定义已变化或仍被引用，请核对后重试。","Check for a duplicate key, a changed definition or a type still in use.","キーの重複、変更、使用状況を確認してください。","請檢查類型鍵是否重複、已變更或仍被引用。"),
                        404=>l.text("找不到内容类型。","Content type not found.","タイプが見つかりません。","找不到內容類型。"),
                        _=>l.text("请检查名称、键和字段 JSON。","Check the name, key and field JSON.","名前、キーと JSON を確認してください。","請檢查名稱、鍵和欄位 JSON。"),
                    }}</p>
                })}
                <p>{l.text("键以小写字母开头。每个类型最多 50 个字段，字段键不能重复。","Start keys with a lowercase letter. Use up to 50 fields with distinct keys.","キーは小文字で始め、重複のないフィールドを最大 50 件設定できます。","鍵以小寫字母開頭。每個類型最多 50 個欄位，欄位鍵不能重複。")}</p>
                <details>
                    <summary>{l.text("字段示例","Field example","フィールド例","欄位範例")}</summary>
                    <pre>{r#"[{"key":"format","label":"Format","field_type":"select","options":["A","B"]}]"#}</pre>
                    <p>"text · textarea · number · boolean · select · date · datetime · image · url · markdown"</p>
                </details>
                <details><summary>{l.text("创建类型","New type","新規作成","建立類型")}</summary>{editor(l,&blank,None)}</details>
                {rows.iter().map(|row|{
                    let d=&row.definition;
                    view!{
                        <details class="sheet">
                            <summary>{d.name.as_str()}" · "{d.key.as_str()}" · "{row.posts_count}{l.text(" 篇文章"," posts"," 件の記事"," 篇文章")}</summary>
                            <ul>{d.fields.iter().map(|f|view!{<li>{f.label.as_str()}" · "{f.key.as_str()}" · "{f.field_type.as_str()}</li>}).collect_view()}</ul>
                            {editor(l,d,Some(row))}
                            <form method="post" action=l.path(PATH)>
                                <input type="hidden" name="action" value="delete"/>
                                <input type="hidden" name="id" value=row.id/>
                                <input type="hidden" name="revision" value=row.revision/>
                                <input type="hidden" name="key" value=d.key.as_str()/>
                                <label><input type="checkbox" name="confirm" value="yes" required disabled=row.posts_count!=0/>
                                    {l.text("确认删除","Confirm deletion","削除を確認","確認刪除")}</label>
                                <button disabled=row.posts_count!=0>{l.text("删除","Delete","削除","刪除")}</button>
                            </form>
                        </details>
                    }
                }).collect_view()}
            </section>
        }.to_html();
        self.document(PATH, title, Scope::Admin, html)
    }
}
