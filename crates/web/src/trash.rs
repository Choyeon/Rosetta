//! Private, server-rendered confirmations for removing and restoring posts.

use super::*;
use rosetta_database::{TrashEntry, TrashKind};

pub fn trash_path(filter: Option<TrashKind>) -> &'static str {
    match filter {
        None => "/admin/trash",
        Some(TrashKind::Post) => "/admin/trash?resource_type=post",
        Some(TrashKind::Comment) => "/admin/trash?resource_type=comment",
    }
}

fn filter_label(l: Lang, filter: Option<TrashKind>) -> &'static str {
    match filter {
        None => l.text("全部", "All", "すべて", "全部"),
        Some(TrashKind::Post) => l.text(
            "文章和草稿",
            "Posts and drafts",
            "記事と下書き",
            "文章和草稿",
        ),
        Some(TrashKind::Comment) => l.text("评论", "Comments", "コメント", "評論"),
    }
}

impl Lang {
    pub(super) fn trash_label(self) -> &'static str {
        self.text("回收站", "Trash", "ゴミ箱", "回收站")
    }
}

pub(super) fn move_to_trash(l: Lang, draft: &Draft<'_>) -> impl IntoView {
    let label = l.text("移入回收站", "Move to trash", "ゴミ箱に移動", "移入回收站");
    let hint = l.text(
        "请先保存修改。回收站会保留服务器上的文章、草稿和修订历史 30 天。",
        "Save your edits first. Trash keeps the post, draft and revisions saved on the server for 30 days.",
        "先に変更を保存してください。サーバーに保存した記事、下書き、変更履歴はゴミ箱に 30 日間残ります。",
        "請先儲存修改。回收站會保留伺服器上的文章、草稿和修訂歷史 30 天。",
    );
    let confirm = l.text(
        "确认移入回收站",
        "Confirm move to trash",
        "ゴミ箱への移動を確定",
        "確認移入回收站",
    );
    view! {
        <details class="remove move-to-trash">
            <summary>{label}</summary>
            <form method="post" action=l.path(&format!("/admin/posts/{}/delete", draft.slug))>
                {drafts::saved_versions(draft)}
                <span>{hint}</span><button class="danger" type="submit">{confirm}</button>
            </form>
        </details>
    }
}

fn restore_hint(l: Lang, entry: &TrashEntry) -> &'static str {
    if entry.resource_type == TrashKind::Comment {
        l.text("保留原审核状态和置顶设置。已通过的评论会随原文公开。","Keep the original status and pin. Approved comments are visible when the post is public.","審査結果と固定状態を維持します。承認済みのコメントは記事の公開時に表示されます。","保留原審核狀態與置頂設定。已通過的評論會隨原文公開。")
    } else if !entry.published {
        l.text(
            "恢复后仅出现在草稿箱，访客不可见。",
            "This returns to Drafts and stays private.",
            "下書きに戻ります。読者には公開されません。",
            "復原後僅出現在草稿匣，訪客不可見。",
        )
    } else if entry.has_draft {
        l.text(
            "原文会立即公开，未发布的修改仍保留在草稿箱。",
            "The post will go live immediately. Pending edits will stay in Drafts.",
            "元の記事はすぐに公開されます。未公開の変更は下書きに残ります。",
            "原文會立即公開，未發佈的修改仍保留在草稿匣。",
        )
    } else {
        l.text(
            "文章会按原网址和发布日期立即公开。",
            "The post will go live immediately with its original URL and publication date.",
            "元の URL と公開日で記事がすぐに公開されます。",
            "文章會按原網址和發佈日期立即公開。",
        )
    }
}

fn entry_row(l: Lang, entry: &TrashEntry) -> impl IntoView {
    let title = if entry.title.is_empty() {
        l.text("未命名文章", "Untitled", "無題", "未命名文章")
    } else {
        &entry.title
    };
    let comment = entry.resource_type == TrashKind::Comment;
    let state = if comment {
        moderation::label(l, entry.status)
    } else {
        match (entry.published, entry.has_draft) {
            (false, _) => l.text("草稿", "Draft", "下書き", "草稿"),
            (true, false) => l.text(
                "删除前已发布",
                "Previously published",
                "削除前は公開",
                "刪除前已發佈",
            ),
            (true, true) => l.text(
                "删除前已发布，含草稿",
                "Previously published with draft",
                "削除前は公開・下書きあり",
                "刪除前已發佈，含草稿",
            ),
        }
    };
    let deleted = l.text("移入时间", "Moved to trash", "移動日時", "移入時間");
    let expires = l.text("到期时间", "Expires", "期限", "到期時間");
    let restore = l.text("恢复", "Restore", "復元", "復原");
    let confirm_restore = l.text("确认恢复", "Confirm restore", "復元を確定", "確認復原");
    let purge = l.text("永久删除", "Delete forever", "完全に削除", "永久刪除");
    let purge_hint = if comment {
        l.text(
            "这条评论将永久删除，无法恢复。",
            "This comment will be permanently deleted.",
            "コメントは完全に削除されます。",
            "這條評論將永久刪除，無法復原。",
        )
    } else {
        l.text(
        "文章、草稿、修订和关联评论将永久删除。单独回收的评论也将无法恢复。",
        "This permanently deletes the post, draft, revisions and attached comments. Separately trashed comments can no longer be restored.",
        "記事、下書き、変更履歴、付随コメントを完全に削除します。個別に移動したコメントも復元できなくなります。",
        "文章、草稿、修訂和附屬評論將永久刪除。單獨回收的評論也將無法復原。",
    )
    };
    let confirm_purge = l.text(
        "确认永久删除",
        "Confirm permanent deletion",
        "完全な削除を確定",
        "確認永久刪除",
    );
    let heading = format!("trash-title-{}", entry.id);
    view! {
        <li data-trash-id=entry.id>
            <div class="trash-info">
                {entry.comment_id.map(|id|view!{
                    <div class="review-meta">
                        <strong>{filter_label(l,Some(TrashKind::Comment))}" #"{id}</strong>
                        <bdi>{entry.author_name.as_deref().unwrap_or_default()}</bdi>
                        {entry.is_pinned.unwrap_or(false).then(||moderation::pinned(l))}
                    </div>
                })}
                <h2 id=heading.clone()>{title}</h2>
                <div class="meta">
                    <span class="draft-state">{state}</span>" · "{article_path(&entry.slug)}
                </div>
                <div class="meta trash-dates">
                    <span>{deleted}" "{entry.deleted_at.as_str()}" UTC"</span>
                    <span>{expires}" "{entry.expires_at.as_str()}" UTC"</span>
                </div>
            </div>
            <div class="trash-actions" role="group" aria-labelledby=heading>
                {(!entry.can_restore).then(||view!{<p class="muted">{l.text(
                    "需先恢复原文章。原文若已永久删除，此评论无法恢复。",
                    "Restore the original post first. If it was permanently deleted, this comment cannot be restored.",
                    "先に元の記事を復元してください。完全に削除された場合は復元できません。",
                    "需先復原原文。原文若已永久刪除，此評論無法復原。")}</p>})}
                {entry.can_restore.then(||view!{<details class="restore-post">
                    <summary>{restore}</summary>
                    <form method="post" action=l.path(&format!("/admin/trash/{}/restore", entry.id))>
                        <span>{restore_hint(l, entry)}</span>
                        <button class="primary" type="submit">{confirm_restore}</button>
                    </form>
                </details>})}
                <details class="purge-post">
                    <summary>{purge}</summary>
                    <form method="post" action=l.path(&format!("/admin/trash/{}/purge", entry.id))>
                        <span>{purge_hint}</span>
                        <button class="danger" type="submit" name="confirm" value="purge">{confirm_purge}</button>
                    </form>
                </details>
            </div>
        </li>
    }
}

fn empty_trash(l: Lang, through_id: i64, filter: Option<TrashKind>) -> impl IntoView {
    let empty = l.text(
        "清空回收站",
        "Empty trash",
        "ゴミ箱を空にする",
        "清空回收站",
    );
    let hint = match filter {
        Some(TrashKind::Post)=>l.text("永久删除所有分页的文章、草稿及其关联评论。单独回收的评论会保留至到期，但无法恢复。","Delete posts, drafts and attached comments on every page. Separately trashed comments remain until expiry but cannot return.","全ページの記事、下書き、付随コメントを完全に削除します。個別に移動したコメントは期限まで残りますが復元できません。","永久刪除所有分頁的文章、草稿和附屬評論。單獨回收的評論保留至到期，但無法復原。"),
        Some(TrashKind::Comment)=>l.text("永久删除所有分页中单独回收的评论。","Permanently delete separately trashed comments on all pages.","全ページの個別に移動したコメントを完全に削除します。","永久刪除所有分頁中單獨回收的評論。"),
        None=>l.text("永久删除所有分页的文章、草稿、修订和全站回收的评论，无法恢复。","Permanently delete posts, drafts, revisions and trashed comments from across the site on every page. This cannot be undone.","全ページの記事、下書き、変更履歴とサイト全体のゴミ箱内のコメントを完全に削除します。","永久刪除所有分頁的文章、草稿、修訂與全站回收的評論，無法復原。")
    };
    let confirm = l.text("确认清空", "Confirm empty trash", "空にする", "確認清空");
    view! {
        <details class="empty-trash">
            <summary>{empty}</summary>
            <form method="post" action=l.path("/admin/trash/empty")>
                {filter.map(|kind|view!{<input type="hidden" name="resource_type" value=if kind==TrashKind::Comment{"comment"}else{"post"}/>})}
                <input type="hidden" name="through_id" value=through_id/>
                <span>{hint}</span>
                <button class="danger" type="submit" name="confirm" value="empty">{confirm}</button>
            </form>
        </details>
    }
}

impl Page<'_> {
    /// Only the first page can offer to empty the items present at render time.
    pub fn trash(
        self,
        items: &[TrashEntry],
        total: i64,
        page: u32,
        more: bool,
        through_id: i64,
    ) -> String {
        self.filtered_trash(None, items, total, page, more, through_id)
    }

    pub fn filtered_trash(
        self,
        filter: Option<TrashKind>,
        items: &[TrashEntry],
        total: i64,
        page: u32,
        more: bool,
        through_id: i64,
    ) -> String {
        let l = self.lang;
        let path = trash_path(filter);
        let title = l.trash_label();
        let hint = l.text(
            "文章、草稿和评论在回收站保留 30 天，到期后自动永久删除。",
            "Posts, drafts and comments stay in Trash for 30 days before automatic permanent deletion.",
            "記事、下書き、コメントはゴミ箱に 30 日間保存され、その後自動で完全に削除されます。",
            "文章、草稿和評論在回收站保留 30 天，到期後自動永久刪除。",
        );
        let empty = l.text(
            "回收站是空的。",
            "Trash is empty.",
            "ゴミ箱は空です。",
            "回收站是空的。",
        );
        let rows = items.iter().map(|entry| entry_row(l, entry)).collect_view();
        let content = view! {
            <section class="manager trash">
                {admin::management_nav(l, "/trash", None)}
                <div class="row">
                    <h1>{title}<small>{total}</small></h1>
                    {(page == 1 && !items.is_empty()).then(|| empty_trash(l, through_id,filter))}
                </div>
                <p class="muted">{hint}</p>
                <nav class="sections review-tabs" aria-label=l.text("类型","Type","種類","類型")>
                    {[None,Some(TrashKind::Post),Some(TrashKind::Comment)].into_iter().map(|kind|view!{
                        <a aria-current=(filter==kind).then_some("page") href=l.path(trash_path(kind))>{filter_label(l,kind)}</a>
                    }).collect_view()}
                </nav>
                {items.is_empty().then(|| view!{<p class="empty">{empty}</p>})}
                <ul class="trash-list">{rows}</ul>
                <div inner_html=pagination(l, path, page, more)></div>
            </section>
        }
        .to_html();
        self.document(&list_path(path, page), title, Scope::Admin, content)
    }

    /// Render the localized failure from the service with safe navigation targets.
    pub fn trash_notice(self, message: &str) -> String {
        let l = self.lang;
        let title = l.trash_label();
        let posts = l.text("文章管理", "Posts", "記事管理", "文章管理");
        let content = view! {
            <section class="manager sheet">
                <h1>{title}</h1>
                <p role="alert">{message}</p>
                <div class="editor-links row">
                    <a href=l.path("/admin/trash")>"← "{title}</a>
                    <a href=l.path("/admin/drafts")>{l.drafts_label()}</a>
                    <a href=l.path("/admin")>{posts}</a>
                </div>
            </section>
        }
        .to_html();
        self.document("/admin/trash", title, Scope::Admin, content)
    }
}
