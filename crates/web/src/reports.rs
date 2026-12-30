//! Native forms keep reporter details out of public HTML and URLs.
use super::*;
use rosetta_database::reports::{Item, Queue, Reason, Status};

pub const REPORTS: &str = "/admin/interaction/comments/reports";

pub(super) fn heading(l: Lang) -> &'static str {
    l.text("评论举报", "Comment reports", "コメントの通報", "評論檢舉")
}

pub fn report_notice(l: Lang, duplicate: bool) -> &'static str {
    if duplicate {
        l.text(
            "你已经举报过这条评论，管理员会尽快处理。",
            "You already reported this comment. It is awaiting review.",
            "このコメントはすでに通報済みです。確認をお待ちください。",
            "你已經檢舉過這則評論，管理員會儘快處理。",
        )
    } else {
        l.text(
            "举报已提交，感谢你的反馈。",
            "Report submitted. Thank you.",
            "通報を受け付けました。ありがとうございます。",
            "檢舉已送出，感謝你的回饋。",
        )
    }
}

fn reason(l: Lang, r: Reason) -> &'static str {
    match r {
        Reason::Spam => l.text("垃圾广告", "Spam", "スパム", "垃圾廣告"),
        Reason::Abuse => l.text("辱骂攻击", "Abuse", "誹謗中傷", "辱罵攻擊"),
        Reason::Offtopic => l.text("无关内容", "Off topic", "無関係な内容", "無關內容"),
        Reason::Other => l.text("其他", "Other", "その他", "其他"),
    }
}

pub(super) fn form<'a>(
    l: Lang,
    slug: &str,
    id: i64,
    page: u32,
    thread: Option<i64>,
    actions: DiscussionActions<'a>,
) -> impl IntoView + 'a {
    let notice = actions.reported.filter(|(target, _)| *target == id);
    let reasons = [Reason::Spam, Reason::Abuse, Reason::Offtopic, Reason::Other];
    view! {
        {notice.map(|(_,duplicate)|view!{<p class="report-notice" role="status">{report_notice(l,duplicate)}</p>})}
        <details class="report-form">
            <summary>{l.text("举报","Report","通報","檢舉")}</summary>
            <form method="post" action=l.path(&format!("/comments/{slug}/report"))>
                <input type="hidden" name="id" value=id/>
                <input type="hidden" name="confirm" value=actions.report_confirm/>
                <input type="hidden" name="page" value=page/>
                {thread.map(|root|view!{<input type="hidden" name="thread" value=root/>})}
                <label>{l.text("举报原因","Reason","通報の理由","檢舉原因")}
                    <select name="reason" required>
                        {reasons.map(|r|view!{<option value=r.key()>{reason(l,r)}</option>})}
                    </select>
                </label>
                <label>{l.text("补充说明（选填，最多 500 字）","Details (optional, up to 500 characters)","補足説明（任意、500文字まで）","補充說明（選填，最多 500 字）")}
                    <textarea name="detail" rows="3" maxlength="500"></textarea>
                </label>
                <button class="primary" type="submit">{l.text("提交举报","Submit report","通報を送信","送出檢舉")}</button>
            </form>
        </details>
    }
}

pub fn report_path(status: Option<Status>, size: i64) -> String {
    let key = status.map_or("all", Status::key);
    format!("{REPORTS}?status={key}&page_size={size}")
}

fn label(l: Lang, status: Option<Status>) -> &'static str {
    match status {
        None => l.text("全部", "All", "すべて", "全部"),
        Some(Status::Open) => l.text("待处理", "Open", "未対応", "待處理"),
        Some(Status::Handled) => l.text("已处理", "Handled", "対応済み", "已處理"),
        Some(Status::Dismissed) => l.text("已驳回", "Dismissed", "却下済み", "已駁回"),
    }
}

fn entry(l: Lang, item: &Item, reviewer: i64, path: &str) -> impl IntoView {
    let guest = l.text("匿名访客", "Anonymous visitor", "匿名の訪問者", "匿名訪客");
    view! {
        <li data-report=item.id data-status=item.status.key()>
            <div class="directory-name">
                <div class="review-meta">
                    <strong>{reason(l,item.reason)}</strong>
                    <span class="review-badge">{label(l,Some(item.status))}</span>
                    <bdi>{item.reporter_name.as_deref().unwrap_or(guest)}</bdi>
                    <time>{item.created_at.as_str()}</time>
                </div>
                <div class="review-post">
                    <bdi>{item.post_title.as_str()}</bdi>" · #"{item.comment_id}" · "
                    <bdi>{item.comment_author.as_str()}</bdi>" · "{moderation::label(l,Some(item.comment_status))}
                </div>
                <blockquote class="comment-text"><bdi>{item.comment_excerpt.as_str()}</bdi></blockquote>
                {item.detail.as_deref().map(|text|view!{<p class="comment-text"><strong>{l.text("补充说明","Details","補足説明","補充說明")}</strong>" · "<bdi>{text}</bdi></p>})}
                {item.handled_at.as_deref().map(|stamp|view!{
                    <div class="review-meta"><bdi>{item.handled_by.as_deref()}</bdi><time>{stamp}</time></div>
                })}
                <form class="review-actions" method="post" action=path>
                    <input type="hidden" name="id" value=item.id/>
                    <input type="hidden" name="reviewer" value=reviewer/>
                    {(item.status!=Status::Handled).then(||view!{
                        <button class="primary" name="status" value="handled">{l.text("标为已处理","Mark handled","対応済みにする","標為已處理")}</button>
                    })}
                    {(item.status!=Status::Dismissed).then(||view!{
                        <button class="secondary" name="status" value="dismissed">{l.text("驳回举报","Dismiss report","通報を却下","駁回檢舉")}</button>
                    })}
                </form>
            </div>
        </li>
    }
}

impl Page<'_> {
    pub fn reports(self, queue: &Queue, status: Option<Status>, reviewer: i64) -> String {
        let l = self.lang;
        let list = &queue.list;
        let page = list.page as u32;
        let path = report_path(status, list.page_size);
        let current = list_path(&path, page);
        let action = l.path(&current);
        let tabs = [
            Some(Status::Open),
            Some(Status::Handled),
            Some(Status::Dismissed),
            None,
        ];
        let content=view!{
            <section class="manager members comment-list review-queue report-queue">
                {admin::management_nav(l,"/comments",None)}
                <h1>{heading(l)}<small>{list.total}</small></h1>
                <a href=l.path(MODERATION)>{moderation::heading(l)}</a>
                <p>{l.text("裁决只更新举报记录。需要隐藏评论时，请到评论管理修改审核状态。","Decisions update the report only. To hide a comment, change its status in moderation.","通報の処理後もコメントの公開状態は変わりません。非表示にするにはコメント管理で変更してください。","裁決只更新檢舉紀錄。需要隱藏評論時，請到評論管理修改審核狀態。")}</p>
                <nav class="sections review-tabs" aria-label=heading(l)>
                    {tabs.map(|state|view!{
                        <a href=l.path(&report_path(state,list.page_size)) aria-current=(state==status).then_some("page")>
                            {label(l,state)}" · "{queue.counts.count(state)}
                        </a>
                    })}
                </nav>
                {list.items.is_empty().then(||view!{<p class="sheet">{l.text("没有符合条件的举报。","No matching reports.","該当する通報はありません。","沒有符合條件的檢舉。")}</p>})}
                <ul>{list.items.iter().map(|row|entry(l,row,reviewer,&action)).collect_view()}</ul>
                <div inner_html=pagination(l,&path,page,list.page<list.total_pages)></div>
            </section>
        }.to_html();
        self.document(&current, heading(l), Scope::Admin, content)
    }
}
