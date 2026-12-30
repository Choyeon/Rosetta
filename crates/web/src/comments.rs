//! Display all user text through escaped Leptos nodes, including the private list.
use super::*;
pub(super) mod posting;
pub(super) mod reactions;
use rosetta_database::{Comment, CommentPage, MyComment};

pub(super) fn title(l: Lang) -> &'static str {
    l.text("我的评论", "My comments", "自分のコメント", "我的評論")
}

fn heading(l: Lang) -> &'static str {
    l.text("文章评论", "Comments", "記事へのコメント", "文章評論")
}

pub(super) fn controls(l: Lang, post: &Post, actions: ArticleActions<'_>) -> impl IntoView {
    let label = l.text("写评论", "Write a comment", "コメントを書く", "寫評論");
    let hint = posting::limit(l, actions.comment_max);
    let submit = l.text("提交评论", "Submit comment", "送信する", "提交評論");
    let sign_in = l.text(
        "登录后评论",
        "Sign in to comment",
        "ログインしてコメント",
        "登入後評論",
    );
    view! {
        <section class="comment-area">
            <a href=l.path(&format!("/comments/{}",post.slug))>{heading(l)}" →"</a>
            {(!actions.comments_open).then(||view!{<p class="muted">{posting::closed(l)}</p>})}
            {(actions.comments_open && actions.guest_comments && actions.reader.is_none()).then(||view!{
                <a class="primary" href=l.path(&format!("/comments/{}#write",post.slug))>{l.text("游客评论","Comment as guest","ゲストでコメント","訪客評論")}</a>
            })}
            {actions.reader.filter(|_|actions.comments_open).map(|(stamp,_)|view!{
                <form method="post" action=l.path("/account/comments")>
                    <input type="hidden" name="slug" value=post.slug.as_str()/>
                    <input type="hidden" name="confirm" value=stamp/>
                    <label>{label}
                        <textarea required name="content" rows="4" aria-describedby="comment-hint"></textarea>
                    </label>
                    <p id="comment-hint" class="muted">{hint}</p>
                    <button class="primary" type="submit">{submit}</button>
                </form>
            })}
            {(actions.comments_open && actions.reader.is_none()).then(||view!{<a class="secondary" href=l.path("/login")>{sign_in}</a>})}
        </section>
    }
}

pub(super) fn text_body(text: &str, at: &str) -> impl IntoView {
    view! {
        <p class="comment-text" dir="auto">{text}</p>
        <time datetime=at>{at.get(..16).unwrap_or(at).replace('T'," ")}" UTC"</time>
    }
}

fn removal(l: Lang, id: i64, version: i64, page: u32, slug: Option<&str>) -> impl IntoView {
    let label = l.text(
        "删除我的评论",
        "Delete my comment",
        "自分のコメントを削除",
        "刪除我的評論",
    );
    let hint = l.text(
        "这条评论将从列表中移除。管理员可在 30 天内从回收站恢复。",
        "This removes the comment from the list. An administrator can restore it from the trash within 30 days.",
        "一覧から削除します。管理者は30日以内にごみ箱から復元できます。",
        "這則評論將從清單中移除。管理員可在 30 天內從回收站復原。",
    );
    let confirm = l.text("确认删除", "Confirm deletion", "削除を確定", "確認刪除");
    view! {
        <details class="own-comment">
            <summary>{label}</summary>
            <form method="post" action=l.path("/account/comments/delete")>
                <input type="hidden" name="id" value=id/>
                <input type="hidden" name="version" value=version/>
                <input type="hidden" name="page" value=page/>
                {slug.map(|slug|view!{<input type="hidden" name="slug" value=slug/>})}
                <p class="muted">{hint}</p>
                <button type="submit" class="danger" name="confirm" value="delete">{confirm}</button>
            </form>
        </details>
    }
}

fn notice(l: Lang) -> impl IntoView {
    let message = l.text(
        "评论已移入回收站。",
        "Comment moved to the trash.",
        "コメントをごみ箱に移動しました。",
        "評論已移入回收站。",
    );
    view! { <p class="bulk-notice" role="status">{message}</p> }
}

fn reply_count(l: Lang, total: i64) -> String {
    let en = if total == 1 { "reply" } else { "replies" };
    format!("{total} {}", l.text("条回复", en, "件の返信", "則回覆"))
}

pub(super) fn like_count(l: Lang, n: i64) -> String {
    let label = l.text(
        "次赞",
        if n == 1 { "like" } else { "likes" },
        "件のいいね",
        "次讚",
    );
    format!("{n} {label}")
}

fn comment_body(l: Lang, row: &Comment) -> impl IntoView {
    let member = l.text("读者", "Reader", "読者", "讀者");
    view! {
        {row.is_pinned.then(||view!{<span class="review-badge">{moderation::pinned(l)}</span>})}
        <strong><bdi>{if row.author_name.is_empty(){member}else{row.author_name.as_str()}}</bdi></strong>
        {row.is_guest.then(||view!{<span class="comment-state">{l.text("游客","Guest","ゲスト","訪客")}</span>})}
        {row.author_website.as_deref().filter(|v|v.starts_with("https://")||v.starts_with("http://")).map(|url|view!{
            <a class="guest-site" rel="ugc nofollow noreferrer" href=url>{l.text("主页","Website","サイト","主頁")}</a>
        })}
        {text_body(&row.content,&row.created_at)}
    }
}

fn tree_message(l: Lang, row: &Comment) -> impl IntoView {
    view! {
        {comment_body(l,row)}
        <span class="comment-state">{like_count(l,row.likes_count)}</span>
    }
}

fn tree_title(l: Lang) -> &'static str {
    l.text(
        "全部评论与回复",
        "All comments and replies",
        "すべてのコメントと返信",
        "所有評論與回覆",
    )
}

fn no_public_comments(l: Lang) -> &'static str {
    l.text(
        "还没有公开评论。",
        "No public comments yet.",
        "公開コメントはまだありません。",
        "還沒有公開評論。",
    )
}

fn message<'a>(
    l: Lang,
    slug: &'a str,
    row: &'a Comment,
    page: u32,
    thread: Option<i64>,
    actions: DiscussionActions<'a>,
) -> impl IntoView + 'a {
    let done = actions.liked == Some(row.id);
    let action = if done {
        l.text("已赞", "Liked", "いいねしました", "已按讚")
    } else {
        l.text("点赞", "Like", "いいね", "按讚")
    };
    view! {
        {comment_body(l,row)}
        <form class="comment-like" id=format!("comment-{}",row.id) method="post" action=l.path(&format!("/comments/{slug}/like"))>
            <input type="hidden" name="id" value=row.id/>
            <input type="hidden" name="page" value=page/>
            {thread.map(|id|view!{<input type="hidden" name="thread" value=id/>})}
            <button type="submit" disabled=done>
                <span aria-hidden="true">{if done {"♥"} else {"♡"}}</span>
                {action}
            </button>
            <span role="status">{like_count(l,row.likes_count)}</span>
            {reactions::link(l,slug,row.id,page,thread,actions.panel)}
        </form>
        {actions.panel.filter(|p|p.comment_id==row.id).map(|p|reactions::picker(l,slug,page,thread,p,actions.confirm))}
        {row.own_version.is_none().then(||reports::form(l,slug,row.id,page,thread,actions))}
        {row.own_version.map(|version|removal(l,row.id,version,if thread.is_some(){1}else{page},Some(slug)))}
    }
}

fn reply_form<'a>(
    l: Lang,
    slug: &'a str,
    id: i64,
    stamp: Option<&'a str>,
    max: usize,
) -> impl IntoView + 'a {
    let label = l.text("回复", "Reply", "返信する", "回覆");
    let submit = l.text("提交回复", "Submit reply", "返信を送信", "送出回覆");
    let hint = posting::limit(l, max);
    stamp.map(|stamp|view!{
        <details class="reply-form">
            <summary>{label}</summary>
            <form method="post" action=l.path("/account/comments")>
                <input type="hidden" name="slug" value=slug/>
                <input type="hidden" name="confirm" value=stamp/>
                <input type="hidden" name="parent_id" value=id/>
                <label>{l.text("回复主评论", "Reply to the original comment", "元のコメントへの返信", "回覆主評論")}
                    <textarea required name="content" rows="3" aria-describedby=format!("reply-hint-{id}")></textarea>
                </label>
                <p id=format!("reply-hint-{id}") class="muted">{hint}</p>
                <button class="primary" type="submit">{submit}</button>
            </form>
        </details>
    })
}

impl Page<'_> {
    pub fn my_comments(self, list: &CommentPage<MyComment>, removed: bool) -> String {
        let l = self.lang;
        let path = "/account/comments";
        let page = list.page as u32;
        let empty = l.text(
            "还没有发表过评论。",
            "No comments yet.",
            "まだコメントはありません。",
            "還沒有發表過評論。",
        );
        let offline = l.text(
            "文章暂不可见",
            "Post unavailable",
            "記事は現在非公開です",
            "文章暫不可見",
        );
        let approved = l.text("已通过", "Approved", "承認済み", "已通過");
        let pending = l.text("待审核", "Pending review", "承認待ち", "待審核");
        let rejected = l.text("已拒绝", "Rejected", "却下済み", "已拒絕");
        let spam = l.text("标记为垃圾", "Marked as spam", "スパム判定", "標記為垃圾");
        let content = view! {
            <section class="manager members reading-history comment-list">
                <a class="back" href=l.path("/account")>{users::account(l)}</a>
                <h1>{title(l)}<small>{list.total}</small></h1>
                {removed.then(|| notice(l))}
                {list.items.is_empty().then(||view!{<p class="sheet">{empty}</p>})}
                <ul>
                    {list.items.iter().map(|row|view!{
                        <li><div class="directory-name">
                            {match row.post_slug.as_deref().zip(row.post_title.as_deref()) {
                                Some((slug,name))=>view!{<a href=l.path(&article_path(slug))><bdi>{name}</bdi></a>}.into_any(),
                                None=>view!{<strong>{offline}</strong>}.into_any(),
                            }}
                            {text_body(&row.content,&row.created_at)}
                            <span class="comment-state">{like_count(l,row.likes_count)}</span>
                            <span class="comment-state">{if row.active {approved} else if row.status=="pending" {pending} else if row.status=="spam" {spam} else {rejected}}</span>
                            {removal(l,row.id,row.version,page,None)}
                        </div></li>
                    }).collect_view()}
                </ul>
                <div inner_html=pagination(l,path,page,list.page<list.total_pages)></div>
            </section>
        }.to_html();
        self.document(&list_path(path, page), title(l), Scope::Admin, content)
    }

    pub fn discussion(
        self,
        slug: &str,
        list: &CommentPage<Comment>,
        removed: bool,
        actions: DiscussionActions<'_>,
    ) -> String {
        let l = self.lang;
        let path = format!("/comments/{slug}");
        let page = list.page as u32;
        let back = l.text("返回文章", "Back to post", "記事に戻る", "返回文章");
        let empty = no_public_comments(l);
        let all = l.text(
            "查看全部回复",
            "View all replies",
            "返信をすべて見る",
            "查看所有回覆",
        );
        let content = view! {
            <section class="manager members reading-history comment-list">
                <a class="back" href=l.path(&article_path(slug))>{back}</a>
                <h1>{heading(l)}<small>{list.total}</small></h1>
                {(list.total>0).then(||view!{
                    <a href=l.path(&format!("{path}/all"))>{tree_title(l)}" →"</a>
                })}
                {removed.then(|| notice(l))}
                {posting::composer(l,slug,None,actions)}
                {list.items.is_empty().then(||view!{<p class="sheet">{empty}</p>})}
                <ul>
                    {list.items.iter().map(|row|view!{
                        <li><div class="directory-name">
                            {message(l,slug,row,page,None,actions)}
                            {posting::reply_link(l,slug,row.id,actions)}
                            {reply_form(l,slug,row.id,actions.confirm.filter(|_|actions.posting.site && actions.posting.open && actions.posting.nested),actions.posting.max)}
                            {(row.reply_total>0).then(||view!{
                                <div class="reply-preview">
                                    <a href=l.path(&format!("{path}?thread={}",row.id))>
                                        {reply_count(l,row.reply_total)}" · "{all}" →"
                                    </a>
                                    {row.replies.iter().map(|reply|view!{
                                        <div class="reply-item">{message(l,slug,reply,page,None,actions)}</div>
                                    }).collect_view()}
                                </div>
                            })}
                        </div></li>
                    }).collect_view()}
                </ul>
                <div inner_html=pagination(l,&path,page,list.page<list.total_pages)></div>
            </section>
        }
        .to_html();
        let url = reactions::current(&path, page, actions.panel);
        self.document(&url, heading(l), Scope::Preview, content)
    }

    /// A public reading view. All interactive controls stay on the paged discussion.
    pub fn comment_tree(self, slug: &str, roots: &[Comment]) -> String {
        let l = self.lang;
        let path = format!("/comments/{slug}");
        let title = tree_title(l);
        let back = l.text(
            "返回讨论",
            "Back to discussion",
            "コメント欄に戻る",
            "返回討論",
        );
        let empty = no_public_comments(l);
        let content = view! {
            <section class="manager members reading-history comment-list">
                <a class="back" href=l.path(&path)>{back}</a>
                <h1>{title}</h1>
                {roots.is_empty().then(||view!{<p class="sheet">{empty}</p>})}
                <ul>
                    {roots.iter().map(|row|view!{
                        <li id=format!("comment-{}",row.id)><div class="directory-name">
                            {tree_message(l,row)}
                            {(!row.replies.is_empty()).then(||view!{
                                <div class="reply-preview">
                                    <a href=l.path(&format!("{path}?thread={}",row.id))>
                                        {reply_count(l,row.reply_total)}" →"
                                    </a>
                                    {row.replies.iter().map(|reply|view!{
                                        <div class="reply-item" id=format!("comment-{}",reply.id)>
                                            {tree_message(l,reply)}
                                        </div>
                                    }).collect_view()}
                                </div>
                            })}
                        </div></li>
                    }).collect_view()}
                </ul>
            </section>
        }
        .to_html();
        self.document(&format!("{path}/all"), title, Scope::Preview, content)
    }

    pub fn thread(
        self,
        slug: &str,
        root: &Comment,
        list: &CommentPage<Comment>,
        actions: DiscussionActions<'_>,
    ) -> String {
        let l = self.lang;
        let path = format!("/comments/{slug}?thread={}", root.id);
        let page = list.page as u32;
        let title = l.text("全部回复", "All replies", "すべての返信", "所有回覆");
        let content = view! {
            <section class="manager members reading-history comment-list">
                <a class="back" href=l.path(&format!("/comments/{slug}"))>{heading(l)}</a>
                <h1>{title}<small>{list.total}</small></h1>
                <div class="thread-root">
                    {message(l,slug,root,page,Some(root.id),actions)}
                    {reply_form(l,slug,root.id,actions.confirm.filter(|_|actions.posting.site && actions.posting.open && actions.posting.nested),actions.posting.max)}
                    {posting::composer(l,slug,Some(root.id),actions)}
                </div>
                <ul>
                    {list.items.iter().map(|reply|view!{
                        <li><div class="directory-name">{message(l,slug,reply,page,Some(root.id),actions)}</div></li>
                    }).collect_view()}
                </ul>
                <div class="pagination">
                    {(page > 1).then(||view!{<a rel="prev" href=l.path(&list_path(&path,page-1))>
                        {l.text("上一页","Previous","前へ","上一頁")}
                    </a>})}
                    {(list.page < list.total_pages).then(||view!{<a rel="next" href=l.path(&list_path(&path,page+1))>
                        {l.text("下一页","Next","次へ","下一頁")}
                    </a>})}
                </div>
            </section>
        }.to_html();
        let url = reactions::current(&path, page, actions.panel);
        self.document(&url, title, Scope::Preview, content)
    }
}
