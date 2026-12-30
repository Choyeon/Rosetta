use super::*;
use rosetta_database::pages::{DeletedPage, PageList};

pub const PATH: &str = "/admin/content/pages";

pub struct Dashboard {
    pub list: PageList,
    pub trash: Vec<DeletedPage>,
    pub bin: u32,
    pub more: bool,
    pub error: u16,
}

fn editor(l: Lang, row: &StandalonePage) -> impl IntoView + use<'_> {
    let data = &row.data;
    let draft = data.status != "published";
    view! {
        <form class="sheet" method="post" action=l.path(PATH)>
            <input type="hidden" name="action" value="save"/>
            {(row.id>0).then(|| view!{
                <input type="hidden" name="id" value=row.id/>
                <input type="hidden" name="revision" value=row.revision/>
            })}
            <label>{l.text("页面别名","Slug","スラッグ","頁面別名")}
                <input name="slug" required maxlength="200" value=data.slug.as_str()/>
            </label>
            <p>{l.text("可用小写字母、数字、中文、下划线和连字符。请避开内建路径。","Use lowercase letters, digits, Chinese characters, underscores or hyphens. Avoid built-in routes.","小文字、数字、漢字、下線、ハイフンが使えます。既存のパスは使えません。","可用小寫字母、數字、中文、底線和連字號。請避開內建路徑。")}</p>
            <label>{l.text("状态","Status","状態","狀態")}
                <select name="status"><option value="draft" selected=draft>{l.text("草稿","Draft","下書き","草稿")}</option>
                <option value="published" selected=!draft>{l.text("已发布","Published","公開","已發佈")}</option></select>
            </label>
            {LANGUAGES.into_iter().enumerate().map(|(i,(key,_))|view!{
                <details open=i==l as usize>
                    <summary>{NAMES[i]}</summary>
                    <label>{l.text("标题","Title","タイトル","標題")}
                        <input name=format!("title_{key}") value=data.title.get(key).map_or("",String::as_str)/>
                    </label>
                    <label>{l.text("正文（纯文本）","Body (plain text)","本文（プレーンテキスト）","內文（純文字）")}
                        <textarea rows="7" name=format!("content_{key}")>{textarea_value(data.content.get(key).map_or("",String::as_str))}</textarea>
                    </label>
                </details>
            }).collect_view()}
            <button class="primary">{l.text("保存","Save","保存","儲存")}</button>
        </form>
    }
}

impl Page<'_> {
    pub fn page_manager(self, state: Dashboard) -> String {
        let l = self.lang;
        let title = l.text("独立页", "Pages", "固定ページ", "獨立頁");
        let Dashboard {
            list,
            trash,
            bin,
            more,
            error,
        } = state;
        let new = StandalonePage::default();
        let prev = l.text("上一页", "Previous", "前へ", "上一頁");
        let next = l.text("下一页", "Next", "次へ", "下一頁");
        let link = |p: i64, b: u32| l.path(&format!("{PATH}?page={p}&bin={b}"));
        let html=view!{
            <section class="sheet">
                <h1>{title}" · "{list.total}</h1>
                {(error>=400).then(||view!{<p role="alert">{match error{
                    400=>l.text("别名已被使用，请更换别名。","This slug is taken. Choose another.","このスラッグは使用中です。","別名已被使用，請更換別名。"),
                    422=>l.text("请检查别名和页面内容。","Check the slug and page content.","スラッグと内容を確認してください。","請檢查別名和頁面內容。"),
                    _=>l.text("页面已变更，请刷新后重试。","Page changed. Reload and try again.","再読み込みしてお試しください。","頁面已變更，請重新整理。"),
                }}</p>})}
                <details><summary>{l.text("新建页面","New page","新規作成","新增頁面")}</summary>{editor(l,&new)}</details>
                {list.items.iter().map(|row|{
                    let live=row.data.status=="published";
                    let label=localized(l,&row.data.title).unwrap_or(&row.data.slug);
                    view!{
                        <details class="sheet">
                            <summary>{label}" · /"{row.data.slug.as_str()}" · "{if live {l.text("已发布","Published","公開","已發佈")}else{l.text("草稿","Draft","下書き","草稿")}}</summary>
                            {live.then(||view!{<a href=l.path(&page_path(&row.data.slug))>{l.text("查看页面","View page","ページを表示","檢視頁面")}</a>})}
                            {editor(l,row)}
                            <form method="post" action=l.path(PATH)>
                                <input type="hidden" name="action" value="delete"/>
                                <input type="hidden" name="id" value=row.id/>
                                <input type="hidden" name="revision" value=row.revision/>
                                <label><input type="checkbox" name="confirm" value="yes" required/>{l.text("确认删除","Confirm removal","削除を確認","確認刪除")}</label>
                                <button>{l.text("移到回收站","Move to trash","ゴミ箱へ","移到回收站")}</button>
                            </form>
                        </details>
                    }
                }).collect_view()}
                <nav class="row">
                    {(list.page>1).then(||view!{<a href=link(list.page-1,bin)>{prev}</a>})}
                    {(list.page<list.total_pages).then(||view!{<a href=link(list.page+1,bin)>{next}</a>})}
                </nav>
            </section>
            <section class="sheet">
                <h2>{l.text("页面回收站（保留 30 天）","Page trash (30 days)","ゴミ箱（30 日間）","頁面回收站（保留 30 天）")}</h2>
                {trash.iter().map(|row|view!{
                    <form method="post" action=l.path(PATH) class="row">
                        <input type="hidden" name="action" value="restore"/>
                        <input type="hidden" name="id" value=row.id/>
                        <span>"/"{row.slug.as_str()}" · "{row.deleted_at.as_str()}</span>
                        <button>{l.text("恢复","Restore","復元","復原")}</button>
                    </form>
                }).collect_view()}
                <nav class="row">
                    {(bin>1).then(||view!{<a href=link(list.page,bin-1)>{prev}</a>})}
                    {more.then(||view!{<a href=link(list.page,bin.saturating_add(1))>{next}</a>})}
                </nav>
            </section>
        }.to_html();
        self.document(PATH, title, Scope::Admin, html)
    }
}
