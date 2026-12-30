//! Native, private inbox. Titles, messages and actor names are untrusted text.
use super::*;
use rosetta_database::notifications::{Inbox, Notification};

pub const NOTIFICATIONS: &str = "/account/notifications";

pub fn notifications_path(page: u32, unread_only: bool) -> String {
    if unread_only {
        list_path(&format!("{NOTIFICATIONS}?unread_only=true"), page)
    } else {
        list_path(NOTIFICATIONS, page)
    }
}

pub(super) fn title(l: Lang) -> &'static str {
    l.text("通知中心", "Notifications", "通知", "通知中心")
}

fn unread_count(l: Lang, n: i64) -> String {
    match l {
        Lang::Zh => format!("未读 {n} 条"),
        Lang::En => format!("{n} unread"),
        Lang::Ja => format!("未読 {n} 件"),
        Lang::Hant => format!("未讀 {n} 則"),
    }
}

fn fields(page: u32, unread_only: bool, confirm: &str) -> impl IntoView {
    view! {
        <input type="hidden" name="page" value=page/>
        <input type="hidden" name="unread_only" value=unread_only.to_string()/>
        <input type="hidden" name="confirm" value=confirm/>
    }
}

fn row<'a>(
    l: Lang,
    item: &'a Notification,
    page: u32,
    unread_only: bool,
    confirm: &'a str,
) -> impl IntoView + 'a {
    let actor = item.actor.as_ref().map(|a| {
        a.nickname
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&a.username)
    });
    let link = item
        .link
        .as_deref()
        .filter(|s| s.starts_with("/comments/") || s.starts_with("/posts/"));
    let at = item.created_at.as_str();
    let open = l.text("查看原文", "Open", "原文を見る", "檢視原文");
    let mark = l.text("标记已读", "Mark read", "既読にする", "標為已讀");
    let delete = l.text("删除", "Delete", "削除", "刪除");
    view! {
        <li class=if item.is_read {"read"} else {"unread"}>
            <div class="notification-body">
                <h2>
                    {(!item.is_read).then(||view!{
                        <span>{l.text("未读","Unread","未読","未讀")}</span>
                    })}
                    <bdi>{item.title.as_str()}</bdi>
                </h2>
                <p dir="auto">{item.message.as_str()}</p>
                <div class="meta">
                    {actor.map(|name|view!{<bdi>{name}</bdi>})}
                    <time datetime=at>{at.get(..16).unwrap_or(at).replace('T'," ")}" UTC"</time>
                    {link.map(|href|view!{<a href=l.path(href)>{open}</a>})}
                </div>
            </div>
            <form method="post" action=l.path(NOTIFICATIONS)>
                {fields(page,unread_only,confirm)}
                <input type="hidden" name="id" value=item.id/>
                {(!item.is_read).then(||view!{
                    <button type="submit" class="secondary" name="action" value="read">{mark}</button>
                })}
                <button type="submit" class="remove-notification" name="action" value="delete">{delete}</button>
            </form>
        </li>
    }
}

fn pages(l: Lang, page: u32, total: i64, unread_only: bool) -> impl IntoView {
    let info = match l {
        Lang::Zh => format!("第 {page} / {total} 页"),
        Lang::En => format!("Page {page} of {total}"),
        Lang::Ja => format!("{page} / {total} ページ"),
        Lang::Hant => format!("第 {page} / {total} 頁"),
    };
    view! {
        <div class="pagination">
            {(page > 1).then(||view!{
                <a rel="prev" href=l.path(&notifications_path(page-1,unread_only))>
                    {l.text("上一页","Previous","前へ","上一頁")}
                </a>
            })}
            <span class="muted">{info}</span>
            {(i64::from(page) < total && page < u32::MAX).then(||view!{
                <a rel="next" href=l.path(&notifications_path(page+1,unread_only))>
                    {l.text("下一页","Next","次へ","下一頁")}
                </a>
            })}
        </div>
    }
}

impl Page<'_> {
    pub fn notifications(self, list: &Inbox, unread_only: bool, confirm: &str) -> String {
        let l = self.lang;
        let page = list.page as u32;
        let path = notifications_path(page, unread_only);
        let mark = l.text(
            "全部已读",
            "Mark all read",
            "すべて既読にする",
            "全部標為已讀",
        );
        let clear = l.text("清空已读", "Clear read", "既読を削除", "清除已讀");
        let refresh = l.text("刷新", "Refresh", "更新", "重新整理");
        let empty = if unread_only {
            l.text(
                "暂无未读通知",
                "No unread notifications",
                "未読の通知はありません",
                "暫無未讀通知",
            )
        } else {
            l.text(
                "暂无通知",
                "No notifications yet",
                "通知はまだありません",
                "暫無通知",
            )
        };
        let content = view! {
            <section class="manager members inbox">
                <a class="back" href=l.path("/account")>{users::account(l)}</a>
                <h1>{title(l)}<small>{unread_count(l,list.unread_count)}</small></h1>
                <div class="inbox-controls">
                    <nav class="folder-filters" aria-label=title(l)>
                        <a href=l.path(NOTIFICATIONS) aria-current=(!unread_only).then_some("page")>
                            {l.text("全部","All","すべて","全部")}
                        </a>
                        <a href=l.path(&notifications_path(1,true)) aria-current=unread_only.then_some("page")>
                            {l.text("只看未读","Unread only","未読のみ","僅看未讀")}
                        </a>
                    </nav>
                    <form method="post" action=l.path(NOTIFICATIONS)>
                        {fields(page,unread_only,confirm)}
                        <button type="submit" class="secondary" name="action" value="read-all"
                            disabled=list.unread_count==0>{mark}</button>
                        <button type="submit" class="secondary" name="action" value="clear-read"
                            disabled=list.read_count==0>{clear}</button>
                        <a href=l.path(&path)>{refresh}</a>
                    </form>
                </div>
                {list.items.is_empty().then(||view!{<p class="sheet">{empty}</p>})}
                <ul>
                    {list.items.iter().map(|n|row(l,n,page,unread_only,confirm)).collect_view()}
                </ul>
                {(list.total_pages > 1).then(||pages(l,page,list.total_pages,unread_only))}
            </section>
        }.to_html();
        self.document(&path, title(l), Scope::Account, content)
    }

    pub fn confirm_clear_read(self, page: u32, unread_only: bool, confirm: &str) -> String {
        let l = self.lang;
        let path = notifications_path(page, unread_only);
        let heading = l.text(
            "清空已读通知",
            "Clear read notifications",
            "既読通知を削除",
            "清除已讀通知",
        );
        let warning = l.text(
            "将永久删除所有已读通知，未读通知会保留。",
            "This permanently deletes all read notifications. Unread notifications will stay in your inbox.",
            "既読の通知をすべて完全に削除します。未読の通知は残ります。",
            "將永久刪除所有已讀通知，未讀通知會保留。",
        );
        let content = view! {
            <section class="manager members inbox">
                <a class="back" href=l.path(&path)>{title(l)}</a>
                <h1>{heading}</h1>
                <div class="sheet">
                    <p>{warning}</p>
                    <form method="post" action=l.path(NOTIFICATIONS)>
                        {fields(page,unread_only,confirm)}
                        <input type="hidden" name="action" value="clear-read"/>
                        <input type="hidden" name="confirmed" value="true"/>
                        <a class="secondary" href=l.path(&path)>{l.text("取消","Cancel","キャンセル","取消")}</a>
                        <button type="submit" class="danger">{l.text("确认清空","Clear read","既読を削除","確認清除")}</button>
                    </form>
                </div>
            </section>
        }.to_html();
        self.document(&path, heading, Scope::Account, content)
    }

    pub fn notification_error(self, path: &str, message: Option<&str>) -> String {
        let l = self.lang;
        let message = message.unwrap_or_else(|| {
            l.text(
                "通知读取失败，请稍后重试",
                "Failed to load notifications, please try again later",
                "通知の読み込みに失敗しました。しばらくしてから再度お試しください",
                "通知載入失敗，請稍後重試",
            )
        });
        let content = view! {
            <section class="manager members inbox">
                <a class="back" href=l.path("/account")>{users::account(l)}</a>
                <h1>{title(l)}</h1>
                <div class="sheet">
                    <p role="alert">{message}</p>
                    <a href=l.path(path)>{l.text("重试","Retry","再試行","重試")}</a>
                </div>
            </section>
        }
        .to_html();
        self.document(path, title(l), Scope::Account, content)
    }
}
