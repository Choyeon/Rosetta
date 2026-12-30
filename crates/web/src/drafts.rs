//! Private draft list and the parts of the editor specific to working copies.

use super::*;
use rosetta_database::DraftSummary;

#[derive(Clone, Copy)]
pub struct ServerDraft<'a> {
    pub version: i64,
    pub saved_at: Option<&'a str>,
    /// The last publication and its version when it differs from the draft's base.
    pub conflict: Option<(&'a Post, &'a str)>,
}

impl Lang {
    pub(super) fn drafts_label(self) -> &'static str {
        self.text("草稿箱", "Drafts", "下書き", "草稿匣")
    }

    pub(super) fn publish_changes(self) -> &'static str {
        self.text("发布修改", "Publish changes", "変更を公開", "發佈修改")
    }
}

pub(super) fn visibility(l: Lang, draft: &Draft<'_>) -> &'static str {
    if draft.withdrawn {
        l.text(
            "文章已撤下，仅自己可见。重新发布时保留原网址和发布日期。",
            "This post is private. Republishing keeps its original URL and publication date.",
            "記事は非公開です。再公開すると、元の URL と公開日が維持されます。",
            "文章已撤下，僅自己可見。重新發佈時保留原網址和發佈日期。",
        )
    } else if draft.editing {
        l.text(
            "保存草稿后，访客仍会看到原文。",
            "Saving a draft leaves the published post unchanged.",
            "下書きを保存しても、公開中の記事は変わりません。",
            "儲存草稿後，訪客仍會看到原文。",
        )
    } else {
        l.text(
            "草稿仅自己可见，发布后访客才能阅读。",
            "Only you can see this draft until you publish it.",
            "公開するまで、下書きは自分だけに表示されます。",
            "草稿僅自己可見，發佈後訪客才能閱讀。",
        )
    }
}

pub(super) fn save_status(l: Lang, saved: &str) -> impl IntoView {
    let label = l.text(
        "已保存到服务器",
        "Saved on server",
        "サーバーに保存済み",
        "已儲存至伺服器",
    );
    view! {<small class="draft-saved" role="status">{label}" · "{saved}" UTC"</small>}
}

pub(super) fn review(l: Lang, post: &Post) -> impl IntoView {
    let (notice, live) = if post.withdrawn {
        (
            l.text(
                "文章已撤下。请核对上次发布版，合并修改后先保存草稿，再重新发布。",
                "This post is offline. Review the last published version, merge your edits and save the draft before republishing.",
                "記事は非公開です。前回の公開版と照らし合わせて変更を反映し、下書きを保存してから再公開してください。",
                "文章已撤下。請核對上次發佈版，合併修改後先儲存草稿，再重新發佈。",
            ),
            l.text("上次发布版", "Last published version", "前回の公開版", "上次發佈版"),
        )
    } else {
        (
            l.text(
                "公开文章已更新。核对下方发布版，合并修改后先保存草稿，再发布。",
                "The published post changed. Review it below, merge your edits and save the draft before publishing.",
                "公開版が更新されました。以下の内容を確認して変更を反映し、下書きを保存してから公開してください。",
                "公開文章已更新。核對下方發佈版，合併修改後先儲存草稿，再發佈。",
            ),
            l.text("当前发布版", "Published now", "現在の公開版", "目前發佈版"),
        )
    };
    let category = l.text("分类", "Category", "カテゴリー", "分類");
    let tags = l.directory_name(Kind::Tag);
    let current = post.category.as_ref().map_or("—", |t| l.term_name(t));
    let names = post
        .tags
        .iter()
        .map(|t| l.term_name(t))
        .collect::<Vec<_>>()
        .join(", ");
    view! {
        <section class="draft-review">
            <p role="alert">{notice}</p>
            <details open>
                <summary>{live}" · "{post.title.as_str()}</summary>
                <p class="meta">{category}" · "{current}" / "{tags}" · "{if names.is_empty() { "—".to_owned() } else { names }}</p>
                <div class="source">{post.body.as_str()}</div>
            </details>
        </section>
    }
}

pub(super) fn acknowledge(l: Lang, hash: &str, withdrawn: bool) -> impl IntoView {
    let label = if withdrawn {
        l.text(
            "我已核对上次发布版",
            "I reviewed the last published version",
            "前回の公開版を確認しました",
            "我已核對上次發佈版",
        )
    } else {
        l.text(
            "我已核对当前发布版",
            "I reviewed the published post",
            "公開版を確認しました",
            "我已核對目前發佈版",
        )
    };
    view! {
        <label class="review-check">
            <input type="checkbox" name="reviewed_version" value=hash/>
            <span>{label}</span>
        </label>
    }
}

pub(super) fn discard(l: Lang, slug: &str, version: i64, published: bool) -> impl IntoView {
    let discard = l.text("丢弃草稿", "Discard draft", "下書きを破棄", "捨棄草稿");
    let hint = if published {
        l.text(
            "服务器上的草稿将永久删除，不会进入回收站。原文仍会公开。",
            "This permanently deletes the draft without moving it to Trash. The post stays online.",
            "下書きはゴミ箱に移動せず、完全に削除されます。元の記事の公開は続きます。",
            "伺服器上的草稿將永久刪除，不會進入回收站。原文仍會公開。",
        )
    } else {
        l.text(
            "这份草稿将永久删除。若想保留 30 天，请改选「移入回收站」。",
            "This permanently deletes the draft. Choose “Move to trash” to keep it for 30 days.",
            "下書きは完全に削除されます。30 日間残すには「ゴミ箱に移動」を選んでください。",
            "這份草稿將永久刪除。若想保留 30 天，請改選「移入回收站」。",
        )
    };
    let confirm = l.text("确认丢弃", "Confirm discard", "破棄を確定", "確認捨棄");
    view! {
        <details class="remove discard-draft">
            <summary>{discard}</summary>
            <form method="post" action=l.path(&format!("/admin/drafts/{slug}/discard"))>
                <input type="hidden" name="version" value=version/>
                <span>{hint}</span><button class="danger" type="submit">{confirm}</button>
            </form>
        </details>
    }
}

pub(super) fn saved_versions(draft: &Draft<'_>) -> impl IntoView {
    view! {
        <input type="hidden" name="version" value=draft.version/>
        {draft.server.map(|d| view! { <input type="hidden" name="draft_version" value=d.version/> })}
    }
}

pub(super) fn withdraw(l: Lang, draft: &Draft<'_>) -> impl IntoView {
    let label = l.text(
        "撤下文章",
        "Unpublish post",
        "記事を非公開にする",
        "撤下文章",
    );
    let hint = l.text(
        "访客将无法阅读这篇文章。草稿箱只保留服务器上已保存的内容，请先保存修改。",
        "Readers will lose access. Only the version saved on the server will be in Drafts. Save your edits first.",
        "読者は記事を閲覧できなくなります。下書きにはサーバーに保存済みの内容だけが残ります。先に変更を保存してください。",
        "訪客將無法閱讀這篇文章。草稿匣只保留伺服器上已儲存的內容，請先儲存修改。",
    );
    let confirm = l.text("确认撤下", "Confirm unpublish", "非公開にする", "確認撤下");
    view! {
        <details class="withdraw">
            <summary>{label}</summary>
            <form method="post" action=l.path(&format!("/admin/posts/{}/withdraw", draft.slug))>
                {saved_versions(draft)}
                <span>{hint}</span><button class="secondary" type="submit">{confirm}</button>
            </form>
        </details>
    }
}

impl Page<'_> {
    pub fn drafts(self, items: &[DraftSummary], total: i64, page: u32, more: bool) -> String {
        let l = self.lang;
        let title = l.drafts_label();
        let new = l.text("写文章", "New post", "記事を書く", "寫文章");
        let empty = l.text(
            "还没有保存到服务器的草稿。",
            "No drafts saved on the server yet.",
            "サーバーに保存した下書きはありません。",
            "還沒有儲存到伺服器的草稿。",
        );
        let untitled = l.text("未命名文章", "Untitled", "無題", "未命名文章");
        let unpublished = l.text("未发布", "Unpublished", "未公開", "未發佈");
        let withdrawn = l.text("已撤下", "Unpublished post", "公開停止中", "已撤下");
        let changes = l.text(
            "未发布的修改",
            "Pending edits",
            "未公開の変更",
            "未發佈的修改",
        );
        let resume = l.text("继续写", "Resume", "続きを書く", "繼續寫");
        let rows = items
            .iter()
            .map(|item| {
                let path = l.path(&format!("/admin/drafts/{}/edit", item.slug));
                let label = if item.title.is_empty() {
                    untitled
                } else {
                    &item.title
                };
                let state = if item.withdrawn {
                    withdrawn
                } else if item.base_version.is_some() {
                    changes
                } else {
                    unpublished
                };
                view! {
                    <li>
                        <div>
                            <a href=path.clone()>{label}</a>
                            <div class="meta">
                                <span class="draft-state">{state}</span>
                                " · "{item.saved_at.as_str()}" UTC · /"{item.slug.as_str()}
                            </div>
                            {item.scheduled_at.as_deref().map(|at| view! {
                                <div class="meta draft-state">{l.scheduled_label()}" · "{schedule::stamp(at)}</div>
                            })}
                        </div>
                        <a class="secondary" href=path>{resume}</a>
                    </li>
                }
            })
            .collect_view();
        let content = view! {
            <section class="manager drafts">
                {admin::management_nav(l, "/drafts", None)}
                <div class="row"><h1>{title}<small>{total}</small></h1>
                    <a class="primary" href=l.path("/admin/posts/new")><span aria-hidden="true">"＋ "</span>{new}</a>
                </div>
                {items.is_empty().then(|| view!{<p class="empty">{empty}</p>})}
                <ul>{rows}</ul>
                <div inner_html=pagination(l, "/admin/drafts", page, more)></div>
            </section>
        }.to_html();
        self.document(
            &list_path("/admin/drafts", page),
            title,
            Scope::Admin,
            content,
        )
    }

    pub fn draft_notice(self, message: &str) -> String {
        let l = self.lang;
        let title = l.drafts_label();
        let content = view! {
            <section class="manager sheet">
                <p role="alert">{message}</p>
                <a href=l.path("/admin/drafts")>"← "{title}</a>
            </section>
        }
        .to_html();
        self.document("/admin/drafts", title, Scope::Admin, content)
    }
}
