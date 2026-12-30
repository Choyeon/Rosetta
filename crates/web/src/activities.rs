use super::*;
use rosetta_database::activities::{Activity, KINDS};

pub const PUBLIC: &str = "/activity";
pub const ADMIN: &str = "/admin/interaction/activities";

pub struct Filter {
    pub kind: Option<String>,
    pub published: Option<bool>,
}

impl Filter {
    pub fn url(&self, l: Lang, admin: bool, page: i64) -> String {
        let mut path = l.path(if admin { ADMIN } else { PUBLIC });
        let mut pairs = Vec::new();
        if let Some(k) = &self.kind {
            pairs.push(format!("type={k}"))
        }
        if admin && let Some(state) = self.published {
            pairs.push(format!("is_published={state}"))
        }
        if page > 1 {
            pairs.push(format!("page={page}"))
        }
        if !pairs.is_empty() {
            path.push('?');
            path.push_str(&pairs.join("&"))
        }
        path
    }
}

fn kind_name(l: Lang, k: &str) -> &'static str {
    match k {
        "article" => l.text("文章", "Article", "記事", "文章"),
        "update" => l.text("更新", "Update", "更新", "更新"),
        "notice" => l.text("通知", "Notice", "お知らせ", "通知"),
        "link" => l.text("友链", "Link", "リンク", "友鏈"),
        _ => l.text("说说", "Status", "つぶやき", "說說"),
    }
}

fn editor(l: Lang, row: Option<&Activity>) -> impl IntoView + use<'_> {
    view! {
        <form method="post" class="sheet">
            {row.map(|a|view!{<input type="hidden" name="id" value=a.id/>})}
            <label>{l.text("类型","Type","種類","類型")}
                <select name="type">{KINDS.into_iter().map(|k|view!{
                    <option value=k selected=row.is_some_and(|a|a.kind==k)>{kind_name(l,k)}</option>
                }).collect_view()}</select>
            </label>
            {LANGUAGES.iter().zip(NAMES).map(|((code,_),name)|view!{
                <label>{name}<textarea name=*code rows="3" maxlength="1000">{textarea_value(row.and_then(|a|a.content.0.get(*code)).map_or("",String::as_str))}</textarea></label>
            }).collect_view()}
            <label><input type="checkbox" name="is_published" checked=row.is_none_or(|a|a.is_published)/>{l.text("发布到时间线","Publish to timeline","公開する","發佈到時間線")}</label>
            <button name="action" value="save">{l.text("保存","Save","保存","儲存")}</button>
        </form>
    }
}

pub(crate) fn pager(l: Lang, page: i64, pages: i64, url: impl Fn(i64) -> String) -> impl IntoView {
    view! {<nav class="pagination">
        {(page>1).then(||view!{<a rel="prev" href=url(page-1)>{l.text("上一页","Previous","前へ","上一頁")}</a>})}
        {(pages>1).then(||format!("{page} / {pages}"))}
        {(page<pages).then(||view!{<a rel="next" href=url(page+1)>{l.text("下一页","Next","次へ","下一頁")}</a>})}
    </nav>}
}

pub(crate) fn deletion(l: Lang, id: i64) -> impl IntoView {
    view! {<details class="remove">
        <summary>{l.text("删除","Delete","削除","刪除")}</summary>
        <form method="post">
            <input type="hidden" name="id" value=id/>
            <button class="danger" name="action" value="delete">{l.text("确认删除","Confirm deletion","削除を確定","確認刪除")}</button>
        </form>
    </details>}
}

pub struct Timeline<'a> {
    pub rows: &'a [Activity],
    pub filter: &'a Filter,
    pub page: i64,
    pub pages: i64,
    pub admin: bool,
    pub signed_in: bool,
    pub invalid: bool,
}

impl Page<'_> {
    pub fn timeline(self, view: Timeline<'_>) -> String {
        let l = self.lang;
        let Timeline {
            rows,
            filter,
            page,
            pages,
            admin,
            signed_in,
            invalid,
        } = view;
        let heading = l.text("动态", "Activity", "タイムライン", "動態");
        let path = if admin { ADMIN } else { PUBLIC };
        let actions = filter.url(l, admin, page);
        let filters=std::iter::once(None).chain(KINDS.map(Some)).map(|kind|{
            let url=Filter{kind:kind.map(str::to_owned),published:filter.published}.url(l,admin,1);
            view!{<a href=url aria-current=(filter.kind.as_deref()==kind).then_some("page")>{kind.map_or(l.text("全部","All","すべて","全部"),|k|kind_name(l,k))}</a>}
        }).collect_view();
        let html=view!{
            <section class="manager">
                <h1>{heading}</h1>
                {invalid.then(||view!{<p role="alert" class="error">{l.text("请检查类型和正文，每种语言最多 1000 字。","Check the type and text. Limit 1,000 characters per language.","種類と本文を確認してください。各言語は1000文字までです。","請檢查類型和正文，每種語言最多 1000 字。")}</p>})}
                {admin.then(||view!{
                    <details class="note-editor" open=rows.is_empty()><summary>{l.text("新增动态","New activity","新規投稿","新增動態")}</summary>{editor(l,None)}</details>
                    <nav>{[None,Some(true),Some(false)].into_iter().map(|state|{
                        let url=Filter{kind:filter.kind.clone(),published:state}.url(l,true,1);
                        view!{<a href=url aria-current=(filter.published==state).then_some("page")>{match state{
                            None=>l.text("所有状态","All states","すべての状態","所有狀態"),
                            Some(true)=>l.text("已发布","Published","公開","已發佈"),
                            Some(false)=>l.text("草稿","Drafts","下書き","草稿"),
                        }}</a>}
                    }).collect_view()}</nav>
                })}
                {(!admin && signed_in).then(||view!{
                    <form method="post" action=l.path(PUBLIC) class="sheet">
                        <label>{l.text("分享近况","Share an update","近況を投稿","分享近況")}<textarea required name="content" maxlength="1000" rows="3"></textarea></label>
                        <button name="action" value="publish">{l.text("发布","Publish","投稿","發佈")}</button>
                    </form>
                })}
                {(!admin && !signed_in).then(||view!{<a href=l.path("/login")>{l.text("登录后发布动态","Sign in to post","ログインして投稿","登入後發佈動態")}</a>})}
                <nav>{filters}</nav>
                {rows.is_empty().then(||view!{<p>{l.text("暂无动态","No activity yet","投稿はありません","暫無動態")}</p>})}
                <ul>{rows.iter().map(|row|view!{
                    <li>
                        <small>{row.author.nickname.as_deref().unwrap_or(&row.author.username)}" · "{kind_name(l,&row.kind)}" · "<time datetime=row.created_at.as_str()>{row.created_at.as_str()}</time></small>
                        <p>{row.content.text(LANGUAGES[l as usize].0)}</p>
                        {admin.then(||view!{
                            <details class="note-editor"><summary>{l.text("编辑","Edit","編集","編輯")}" · ♥ "{row.likes_count}</summary>{editor(l,Some(row))}</details>
                            <div class="row-actions">
                                <form method="post" action=actions.as_str()>
                                    <input type="hidden" name="id" value=row.id/>
                                    <button name="action" value="toggle">{if row.is_published{l.text("取消发布","Unpublish","非公開にする","取消發佈")}else{l.text("发布","Publish","公開","發佈")}}</button>
                                </form>
                                {deletion(l,row.id)}
                            </div>
                        })}
                        {(!admin).then(||view!{
                            <form method="post" action=actions.as_str()>
                                <input type="hidden" name="id" value=row.id/>
                                <button name="action" value="like">{l.text("赞","Like","いいね","讚")}" · "{row.likes_count}</button>
                            </form>
                        })}
                    </li>
                }).collect_view()}</ul>
                {pager(l,page,pages,|p|filter.url(l,admin,p))}
            </section>
        }.to_html();
        self.document(
            path,
            heading,
            if admin { Scope::Admin } else { Scope::Public },
            html,
        )
    }
}
