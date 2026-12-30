//! Scheduling always uses the saved server snapshot, even without scripts.

use super::*;
use rosetta_database::ScheduledDraft;

impl Lang {
    pub(super) fn scheduled_label(self) -> &'static str {
        self.text("待发布", "Scheduled", "公開予約", "待發佈")
    }
}

pub(super) fn stamp(at: &str) -> impl IntoView {
    let text = at
        .trim_end_matches('Z')
        .trim_end_matches('0')
        .trim_end_matches('.')
        .replace('T', " ");
    view! {<time datetime=at>{format!("{text} UTC")}</time>}
}

pub(super) fn warning(l: Lang, at: &str) -> impl IntoView {
    let hint = l.text(
        "再次保存、撤下或移入回收站会取消排期。",
        "Saving again, unpublishing or moving to Trash cancels this schedule.",
        "再保存、公開停止、ゴミ箱への移動で予約は取り消されます。",
        "再次儲存、撤下或移至回收站會取消排程。",
    );
    view! {<small class="scheduled-warning">{l.scheduled_label()}" · "{stamp(at)}<br/>{hint}</small>}
}

fn controls(l: Lang, slug: &str, version: i64, at: Option<&str>, queue: bool) -> impl IntoView {
    let path = l.path(&format!("/admin/drafts/{slug}/schedule"));
    let action = if at.is_some() {
        l.text("改期", "Reschedule", "日時を変更", "改期")
    } else {
        l.text(
            "设置定时发布",
            "Schedule publication",
            "公開を予約",
            "設定定時發佈",
        )
    };
    let date = l.text("发布时间", "Publish at", "公開日時", "發佈時間");
    let local = l.text("本地时间", "Local time", "現地時間", "本地時間");
    let invalid = l.text(
        "这个本地时间不存在，请选择其他时间。",
        "This local time does not exist. Choose a different time.",
        "この現地時刻は存在しません。別の時刻を選んでください。",
        "這個本地時間不存在，請選擇其他時間。",
    );
    let save = l.text("保存排期", "Save schedule", "予約を保存", "儲存排程");
    let cancel = l.text("取消定时", "Cancel schedule", "予約を取り消す", "取消定時");
    let publish = l.text("立即发布", "Publish now", "今すぐ公開", "立即發佈");
    let confirm = l.text("确认发布", "Confirm publication", "公開を確定", "確認發佈");
    let initial = at.and_then(|v| v.get(..19)).unwrap_or_default();
    view! {
        <div class="schedule-tools">
            <details class="set-schedule">
                <summary>{action}</summary>
                <form method="post" action=path.clone()>
                    <input type="hidden" name="version" value=version/>
                    <input type="hidden" name="action" value="schedule"/>
                    <label>{date}" · "<span data-local=local>"UTC"</span>
                        <input name="scheduled_at" type="datetime-local" step="1" value=initial data-utc=at data-invalid=invalid required/>
                    </label>
                    <output class="meta"></output>
                    <button class="primary" type="submit">{save}</button>
                </form>
            </details>
            {at.is_some().then(|| view!{
                <form class="cancel-schedule" method="post" action=path.clone()>
                    <input type="hidden" name="version" value=version/>
                    <button type="submit" name="action" value="cancel">{cancel}</button>
                </form>
            })}
            {queue.then(|| view!{
                <details class="publish-now">
                    <summary>{publish}</summary>
                    <form method="post" action=path>
                        <input type="hidden" name="version" value=version/>
                        <button class="primary" type="submit" name="action" value="publish">{confirm}</button>
                    </form>
                </details>
            })}
        </div>
    }
}

pub(super) fn editor(
    l: Lang,
    slug: &str,
    version: i64,
    at: Option<&str>,
    complete: bool,
) -> impl IntoView {
    let heading = l.text("定时发布", "Schedule publication", "公開予約", "定時發佈");
    let hint = if complete {
        l.text(
            "只发布服务器已保存的版本。请先保存修改。",
            "Only the saved version will be published. Save any changes first.",
            "サーバーに保存した版が公開されます。先に変更を保存してください。",
            "僅發佈伺服器已儲存的版本。請先儲存修改。",
        )
    } else {
        l.text(
            "请先填写标题和正文并保存草稿。",
            "Save a title and content before scheduling.",
            "タイトルと本文を入力して下書きを保存してください。",
            "請先填寫標題和內文並儲存草稿。",
        )
    };
    view! {
        <section class="schedule-panel">
            <h2>{heading}</h2>
            <p class="meta">{hint}</p>
            {complete.then(|| controls(l, slug, version, at, false))}
        </section>
    }
}

impl Page<'_> {
    pub fn scheduled(
        self,
        items: &[ScheduledDraft],
        page: u32,
        more: bool,
        notice: Option<&str>,
    ) -> String {
        let l = self.lang;
        let title = l.scheduled_label();
        let path = "/admin/scheduled";
        let refresh = l.text("刷新", "Refresh", "更新", "重新整理");
        let intro = l.text("按 UTC 时间排序。服务每分钟检查一次，刷新也会发布已到期的草稿。",
            "Listed in UTC. The server checks every minute. Refreshing also publishes due drafts.",
            "UTC 順に表示します。毎分の確認時とページの更新時に、予約時刻を過ぎた下書きが公開されます。",
            "依 UTC 時間排序。伺服器每分鐘檢查一次，重新整理也會發佈已到期的草稿。");
        let empty = l.text(
            "暂无定时发布的草稿。",
            "No drafts are scheduled.",
            "公開予約はありません。",
            "尚無定時發佈的草稿。",
        );
        let message = match notice {
            Some("saved") => Some(l.text(
                "已保存排期。",
                "Schedule saved.",
                "予約を保存しました。",
                "已儲存排程。",
            )),
            Some("cancelled") => Some(l.text(
                "已取消定时，草稿仍在草稿箱。",
                "Schedule cancelled. The draft remains in Drafts.",
                "予約を取り消しました。下書きは保存されています。",
                "已取消定時，草稿仍在草稿匣。",
            )),
            Some("published") => Some(l.text(
                "文章已发布。",
                "Post published.",
                "公開しました。",
                "文章已發佈。",
            )),
            _ => None,
        };
        let rows = items.iter().map(|item| view! {
            <li>
                <div>
                    <div class="draft-state">{stamp(&item.scheduled_at)}</div>
                    <a href=l.path(&format!("/admin/drafts/{}/edit",item.slug))>{item.title.as_str()}</a>
                    <div class="meta">{article_path(&item.slug)}</div>
                </div>
                {controls(l, &item.slug, item.version, Some(&item.scheduled_at), true)}
            </li>
        }).collect_view();
        let here = list_path(path, page);
        let content = view! {
            <section class="manager scheduled">
                {admin::management_nav(l, "/scheduled", None)}
                <div class="row"><h1>{title}</h1>
                    <a class="secondary" href=l.path(&here)>{refresh}</a>
                </div>
                {message.map(|msg| view!{<p class="scheduled-warning" role="status">{msg}</p>})}
                <p class="meta">{intro}</p>
                {items.is_empty().then(|| view!{<p class="empty">{empty}" "<a href=l.path("/admin/drafts")>{l.drafts_label()}</a></p>})}
                <ul>{rows}</ul>
                <div inner_html=pagination(l, path, page, more)></div>
            </section>
        }.to_html();
        self.document(&here, title, Scope::Admin, content)
    }

    pub fn schedule_error(self, slug: &str, message: &str) -> String {
        let l = self.lang;
        let back = l.text("查看草稿", "Review draft", "下書きを確認", "查看草稿");
        let content = view! {
            <section class="manager sheet">
                <p role="alert">{message}</p>
                <a href=l.path(&format!("/admin/drafts/{slug}/edit"))>{back}</a>
                <a href=l.path("/admin/scheduled")>{l.scheduled_label()}</a>
            </section>
        }
        .to_html();
        self.document(
            "/admin/scheduled",
            l.scheduled_label(),
            Scope::Admin,
            content,
        )
    }
}
