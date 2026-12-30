//! Script-free forms for scheduled homepage content.
use super::*;
use rosetta_database::announcements::{Announcement, Channel, Entry};

pub const PATH: &str = "/admin/interaction/announcements";

pub trait Panel: Channel {
    const PATH: &'static str;
    fn heading(l: Lang) -> &'static str;
    fn label(&self) -> &str;
    fn inputs(&self, l: Lang) -> String;
}

impl Panel for Announcement {
    const PATH: &'static str = PATH;
    fn heading(l: Lang) -> &'static str {
        l.text("公告管理", "Announcements", "お知らせ管理", "公告管理")
    }
    fn label(&self) -> &str {
        &self.title
    }
    fn inputs(&self, l: Lang) -> String {
        let options = [
            ("info", l.text("信息", "Information", "お知らせ", "資訊")),
            ("warning", l.text("警告", "Warning", "警告", "警告")),
            ("success", l.text("成功", "Success", "成功", "成功")),
            ("error", l.text("错误", "Error", "エラー", "錯誤")),
        ];
        view! {
            <label>{l.text("标题","Title","タイトル","標題")}<input required name="title" maxlength="200" value=&self.title/></label>
            <label>{l.text("正文","Message","本文","內文")}<textarea required name="content" rows="4" maxlength="2000">{textarea_value(&self.content)}</textarea></label>
            <label>{l.text("类型","Type","種類","類型")}
                <select name="type">{options.into_iter().map(|(key,text)|view!{<option value=key selected=key==self.kind>{text}</option>}).collect_view()}</select>
            </label>
            <label><input type="checkbox" name="is_dismissible" checked=self.is_dismissible/>{l.text("允许关闭","Allow dismissal","閉じることを許可","允許關閉")}</label>
        }.to_html()
    }
}

fn editor<'a, T: Panel>(l: Lang, row: &'a Entry<T>) -> impl IntoView + use<'a, T> {
    view! {
        <form method="post" class="sheet" action=l.path(T::PATH)>
            <input type="hidden" name="action" value="save"/>
            {(row.id!=0).then(|| view!{<input type="hidden" name="id" value=row.id/>})}
            <div class="sheet" inner_html=row.fields.inputs(l)></div>
            <label>{l.text("排序（小值优先）","Order (lowest first)","順序（昇順）","排序（小值優先）")}
                <input name="sort_order" type="number" min="0" required value=row.sort_order/>
            </label>
            <label>{l.text("开始时间 UTC","Starts at UTC","開始日時 UTC","開始時間 UTC")}
                <input name="start_time" placeholder="2030-01-01T00:00:00Z" value=row.start_time.as_deref().unwrap_or_default()/>
            </label>
            <label>{l.text("结束时间 UTC","Ends at UTC","終了日時 UTC","結束時間 UTC")}
                <input name="end_time" placeholder="2030-02-01T00:00:00Z" value=row.end_time.as_deref().unwrap_or_default()/>
            </label>
            <label><input name="is_active" type="checkbox" checked=row.is_active/>{l.text("启用","Enabled","有効","啟用")}</label>
            <button type="submit" class="primary">{l.text("保存","Save","保存","儲存")}</button>
        </form>
    }
}

impl Page<'_> {
    pub fn scheduled_content<T: Panel>(
        self,
        entries: &[Entry<T>],
        now: &str,
        error: Option<&str>,
    ) -> String {
        let l = self.lang;
        let heading = T::heading(l);
        let draft = Entry::<T>::new(now);
        let rows=entries.iter().map(|row|{
            let state=if !row.is_active {
                l.text("已停用","Disabled","無効","已停用")
            } else if row.start_time.as_deref().is_some_and(|t|t>now) {
                l.text("待生效","Scheduled","公開予定","待生效")
            } else if row.end_time.as_deref().is_some_and(|t|t<now) {
                l.text("已过期","Expired","終了","已過期")
            } else {
                l.text("展示中","Live","公開中","展示中")
            };
            view!{
                <li>
                    <details class="note-editor">
                        <summary><small>{row.sort_order}" · "{state}" · "</small>{row.fields.label()}" · "{l.text("编辑","Edit","編集","編輯")}</summary>
                        {editor(l,row)}
                    </details>
                    <div class="row-actions">
                        <form method="post" action=l.path(T::PATH)>
                            <input type="hidden" name="id" value=row.id/>
                            <button name="action" value="toggle">{if row.is_active {l.text("停用","Disable","無効にする","停用")} else {l.text("启用","Enable","有効にする","啟用")}}</button>
                        </form>
                        <details class="remove">
                            <summary>{l.text("删除","Delete","削除","刪除")}</summary>
                            <form method="post" action=l.path(T::PATH)>
                                <input type="hidden" name="id" value=row.id/>
                                <button class="danger" name="action" value="delete">{l.text("确认删除","Confirm deletion","削除を確定","確認刪除")}</button>
                            </form>
                        </details>
                    </div>
                </li>
            }
        }).collect_view();
        let html=view!{
            <section class="manager">
                <div class="row"><h1>{heading}<small>{entries.len()}</small></h1><a href=l.path("/admin")>{l.text("返回后台","Dashboard","管理画面へ","返回後台")}</a></div>
                {error.map(|message| view!{<p role="alert" class="error">{message}</p>})}
                <p>{l.text("时间留空表示不限制。无时区的时间按 UTC 处理。","Leave dates blank for no limit. Times without a zone use UTC.","空欄は制限なし。タイムゾーンの指定がない日時は UTC です。","時間留空表示不限制。無時區的時間按 UTC 處理。")}</p>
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
