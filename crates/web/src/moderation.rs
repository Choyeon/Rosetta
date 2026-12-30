//! Server-rendered staff queue with one form per decision and no script dependency.
use super::*;
use rosetta_database::{
    CommentPage,
    moderation::{Entry, Status},
};

pub const MODERATION: &str = "/admin/interaction/comments";

pub struct ModerationView<'a> {
    pub list: &'a CommentPage<Entry>,
    pub status: Option<Status>,
    pub reported_only: bool,
    pub keyword: &'a str,
    pub path: &'a str,
    pub reviewer: i64,
}

pub(super) fn heading(l: Lang) -> &'static str {
    l.text("评论管理", "Moderate comments", "コメント管理", "評論管理")
}

pub(super) fn pinned(l: Lang) -> &'static str {
    l.text("已置顶", "Pinned", "固定中", "已置頂")
}

pub(super) fn label(l: Lang, state: Option<Status>) -> &'static str {
    match state {
        None => l.text("全部", "All", "すべて", "全部"),
        Some(Status::Pending) => l.text("待审核", "Pending", "承認待ち", "待審核"),
        Some(Status::Approved) => l.text("已通过", "Approved", "承認済み", "已通過"),
        Some(Status::Rejected) => l.text("已拒绝", "Rejected", "却下済み", "已拒絕"),
        Some(Status::Spam) => l.text("垃圾", "Spam", "スパム", "垃圾"),
    }
}

fn action(l: Lang, state: Status) -> &'static str {
    match state {
        Status::Pending => l.text("转为待审", "Return to queue", "保留に戻す", "轉為待審"),
        Status::Approved => l.text("通过", "Approve", "承認", "通過"),
        Status::Rejected => l.text("拒绝", "Reject", "却下", "拒絕"),
        Status::Spam => l.text("标为垃圾", "Mark as spam", "スパムにする", "標為垃圾"),
    }
}

fn filters(l: Lang, q: &ModerationView<'_>) -> impl IntoView {
    let size = q.list.page_size;
    let mut sizes = vec![10, 20, 50, 100];
    if !sizes.contains(&size) {
        sizes.push(size);
    }
    view! {
        <form class="review-search" role="search" method="get" action=l.path(MODERATION)>
            <label>{l.text("评论内容或署名","Comment or author","本文または投稿者名","評論內容或署名")}
                <input type="search" name="keyword" value=q.keyword maxlength="256" autocomplete="off"/>
            </label>
            <label>{l.text("每页","Per page","表示件数","每頁")}
                <select name="page_size">
                    {sizes.into_iter().map(|n|view!{<option value=n selected=n==size>{n}</option>}).collect_view()}
                </select>
            </label>
            {q.reported_only.then(||view!{<input type="hidden" name="reported_only" value="true"/>})}
            <input type="hidden" name="status" value=q.status.map_or("all",Status::key)/>
            <button class="primary">{l.text("搜索","Search","検索","搜尋")}</button>
            <a class="secondary" href=l.path(MODERATION)>{l.text("清除","Clear","クリア","清除")}</a>
        </form>
        <nav class="sections review-tabs" aria-label=l.text("审核状态","Review status","承認状態","審核狀態")>
            {std::iter::once(None).chain(Status::ALL.map(Some)).map(|state|{
                let path=moderation_path(state,q.keyword,size,q.reported_only);
                view!{<a aria-current=(q.status==state).then_some("page") href=l.path(&path)>{label(l,state)}</a>}
            }).collect_view()}
        </nav>
        <div class="review-links">
            <a class="secondary" href=l.path(&moderation_path(q.status,q.keyword,size,!q.reported_only))>
                {if q.reported_only {l.text("取消举报筛选","Clear report filter","通報の絞り込みを解除","取消檢舉篩選")}else{l.text("仅看被举报","Only reported comments","通報されたコメントのみ","只看被檢舉")}}
            </a>
            <a href=l.path(REPORTS)>{reports::heading(l)}</a>
        </div>
    }
}

pub fn moderation_path(
    status: Option<Status>,
    keyword: &str,
    size: i64,
    reported_only: bool,
) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    let mut pairs = Vec::new();
    if let Some(state) = status {
        pairs.push(format!("status={}", state.key()));
    }
    if !keyword.is_empty() {
        pairs.push(format!(
            "keyword={}",
            utf8_percent_encode(keyword, NON_ALPHANUMERIC)
        ));
    }
    if size != 10 {
        pairs.push(format!("page_size={size}"));
    }
    if reported_only {
        pairs.push("reported_only=true".to_owned());
    }
    if pairs.is_empty() {
        MODERATION.into()
    } else {
        format!("{MODERATION}?{}", pairs.join("&"))
    }
}

fn identity(row: &Entry, reviewer: i64) -> impl IntoView {
    view! {
        <input type="hidden" name="id" value=row.id/>
        <input type="hidden" name="reviewer" value=reviewer/>
        <input type="hidden" name="version" value=row.version/>
    }
}

fn batch_controls(l: Lang, q: &ModerationView<'_>, current: &str) -> impl IntoView {
    let target = current.replacen(MODERATION, &format!("{MODERATION}/batch"), 1);
    let move_label = l.text("移入回收站", "Move to trash", "ゴミ箱に移動", "移入回收站");
    view! {
        <form id="review-batch" class="review-batch" method="post" action=l.path(&target)>
            <input type="hidden" name="reviewer" value=q.reviewer/>
            <label>{l.text("批量操作","Bulk action","一括操作","批次操作")}
                <select name="action" required>
                    <option value="">{l.text("选择操作","Choose action","操作を選択","選擇操作")}</option>
                    <option value="approve">{action(l,Status::Approved)}</option>
                    <option value="reject">{action(l,Status::Rejected)}</option>
                    <option value="spam">{action(l,Status::Spam)}</option>
                    <option value="delete">{move_label}</option>
                </select>
            </label>
            <button type="submit" class="primary">{l.text("确认处理所选评论","Apply to selected","選択したコメントに適用","確認處理所選評論")}</button>
            <button class="secondary" type="reset">{l.text("取消选择","Deselect all","選択を解除","取消選取")}</button>
            <p class="muted">{l.text("仅处理本页勾选的评论。移入回收站后可保留 30 天。","Only checked comments on this page are affected. Trash keeps them for 30 days.","このページで選択したコメントのみが対象です。ゴミ箱には30日間保存されます。","僅處理本頁勾選的評論。移入回收站後保留 30 天。")}</p>
        </form>
    }
}

fn entry(l: Lang, row: &Entry, reviewer: i64, path: &str) -> impl IntoView {
    let pin = if row.is_pinned {
        l.text("取消置顶", "Unpin", "固定を解除", "取消置頂")
    } else {
        l.text("置顶", "Pin", "固定する", "置頂")
    };
    let buttons=[Status::Approved, Status::Rejected, Status::Spam, Status::Pending].into_iter()
        .filter(|&s|s!=row.status).map(|state|view!{
            <button class=if state==Status::Approved{"primary"}else{"secondary"} name="action" value=state.key()>{action(l,state)}</button>
        }).collect_view();
    let edit = l.text("编辑评论", "Edit comment", "コメントを編集", "編輯評論");
    view! {
        <li data-id=row.id data-status=row.status.key()>
            <div class="directory-name">
                <div class="review-meta">
                    <label class="review-check">
                        <input type="checkbox" name="selected" form="review-batch" value=format!("{}:{}",row.id,row.version)/>
                        <span>{l.text("选择","Select","選択","選取")}" #"{row.id}</span>
                    </label>
                    <strong><bdi>{row.author_name.as_str()}</bdi></strong>
                    {row.parent_id.map(|id|view!{
                        <span>{l.text("回复","Reply to","返信先","回覆")}" #"{id}" · "<bdi>{row.parent_name.as_deref()}</bdi></span>
                    })}
                    {row.username.as_ref().map(|name|view!{<bdi>"@"{name.as_str()}</bdi>})}
                    {(row.enabled==Some(false)).then(||view!{<span class="blocked">{l.text("账号已停用","Account disabled","無効なアカウント","帳號已停用")}</span>})}
                    {row.staff.unwrap_or(false).then(||view!{<span>{l.text("管理员","Staff","管理者","管理員")}</span>})}
                    <span class="review-badge">{label(l,Some(row.status))}</span>
                    {row.reported_at.is_some().then(||view!{<a class="review-badge" href=l.path(REPORTS)>{l.text("有待处理举报","Open report","未対応の通報","有待處理檢舉")}</a>})}
                    {row.is_pinned.then(||view!{<span class="review-badge">{pinned(l)}</span>})}
                </div>
                <div class="review-post">
                    {if row.visible {
                        view!{<a href=l.path(&article_path(&row.slug))><bdi>{row.title.as_str()}</bdi></a>}.into_any()
                    }else{
                        view!{<span>{l.text("未公开","Unpublished","非公開","未公開")}" · "<bdi>{row.title.as_str()}</bdi></span>}.into_any()
                    }}
                </div>
                {comments::text_body(&row.content,&row.created_at)}
                <span class="comment-state">{comments::like_count(l,row.likes_count)}</span>
                <form class="review-actions" method="post" action=path>
                    {identity(row,reviewer)}
                    {buttons}
                    <button class="secondary" name="action" value=if row.is_pinned{"unpin"}else{"pin"}>{pin}</button>
                </form>
                <details>
                    <summary>{edit}</summary>
                    <form method="post" action=path>
                        {identity(row,reviewer)}
                        <label>{l.text("正文（2 至 3000 字）","Text (2–3,000 characters)","本文（2～3000文字）","正文（2 至 3000 字）")}
                            <textarea name="content" required rows="5">{textarea_value(&row.content)}</textarea>
                        </label>
                        <button class="primary" name="action" value="edit">{l.text("保存修改","Save changes","変更を保存","儲存修改")}</button>
                    </form>
                </details>
                <details class="move-to-trash">
                    <summary>{l.text("移入回收站","Move to trash","ゴミ箱に移動","移入回收站")}</summary>
                    <form method="post" action=path>
                        {identity(row,reviewer)}
                        <span>{l.text("评论将从文章和个人中心移除，回收站保留 30 天。","Remove this comment from the post and account. Trash keeps it for 30 days.","記事とアカウントからコメントを削除し、ゴミ箱に30日間保存します。","評論將從文章與個人中心移除，回收站保留 30 天。")}</span>
                        <button class="danger" name="action" value="delete">{l.text("确认移入回收站","Confirm move to trash","ゴミ箱への移動を確定","確認移入回收站")}</button>
                    </form>
                </details>
            </div>
        </li>
    }
}

impl Page<'_> {
    pub fn moderation_error(self, path: &str, message: &str) -> String {
        let l = self.lang;
        let back = l.text(
            "重新查看评论列表",
            "Reload comment list",
            "コメント一覧を更新",
            "重新檢視評論列表",
        );
        let content = view! {
            <section class="empty">
                <h1>{heading(l)}</h1>
                <p role="alert">{message}</p>
                <a class="secondary" href=l.path(path)>{back}</a>
            </section>
        }
        .to_html();
        self.document(path, heading(l), Scope::Admin, content)
    }

    pub fn moderation(self, q: ModerationView<'_>) -> String {
        let l = self.lang;
        let page = q.list.page as u32;
        let current = list_path(q.path, page);
        let path = l.path(&current);
        let content=view!{
            <section class="manager members comment-list review-queue">
                {admin::management_nav(l,"/comments",None)}
                <h1>{heading(l)}<small>{q.list.total}</small></h1>
                <a class="review-trash" href=l.path(trash_path(Some(rosetta_database::TrashKind::Comment)))>
                    {l.text("查看已回收的评论","View trashed comments","ゴミ箱のコメントを見る","查看已回收的評論")}
                </a>
                {filters(l,&q)}
                {(!q.list.items.is_empty()).then(||batch_controls(l,&q,&current))}
                {q.list.items.is_empty().then(||view!{<p class="sheet">{l.text("没有符合条件的评论。","No matching comments.","該当するコメントはありません。","沒有符合條件的評論。")}</p>})}
                <ul>{q.list.items.iter().map(|row|entry(l,row,q.reviewer,&path)).collect_view()}</ul>
                <div inner_html=pagination(l,q.path,page,q.list.page<q.list.total_pages)></div>
            </section>
        }.to_html();
        self.document(&current, heading(l), Scope::Admin, content)
    }
}
