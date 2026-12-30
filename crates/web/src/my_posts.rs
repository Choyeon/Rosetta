//! The account list is available even after the author loses staff access.
use super::*;
use rosetta_database::{MyPostStatus, MyPosts};

pub(super) fn title(l: Lang) -> &'static str {
    l.text("我的文章", "My posts", "自分の記事", "我的文章")
}

impl Page<'_> {
    pub fn my_posts(self, list: &MyPosts, page: u32, staff: bool) -> String {
        let l = self.lang;
        let path = "/account/posts";
        let empty = l.text(
            "还没有文章或草稿。",
            "No posts or drafts yet.",
            "記事や下書きはまだありません。",
            "還沒有文章或草稿。",
        );
        let order = l.text(
            "按创建时间从新到旧排列。",
            "Newest first by creation date.",
            "作成日時の新しい順です。",
            "按建立時間從新到舊排列。",
        );
        let minutes = l.text("分钟阅读", "min read", "分で読めます", "分鐘閱讀");
        let edit = l.text("编辑", "Edit", "編集", "編輯");
        let edits = l.text("另有草稿", "Saved edits", "下書きあり", "另有草稿");
        let content = view! {
            <section class="manager members reading-history my-posts">
                <a class="back" href=l.path("/account")>{users::account(l)}</a>
                <h1>{title(l)}<small>{list.total}</small></h1>
                <p class="muted">{order}</p>
                {list.items.is_empty().then(||view!{<p class="sheet">{empty}</p>})}
                <ul>
                    {list.items.iter().map(|row| {
                        let status = match row.status {
                            MyPostStatus::Published => l.text("已发布","Published","公開中","已發佈"),
                            MyPostStatus::Draft => l.text("草稿","Draft","下書き","草稿"),
                            MyPostStatus::Withdrawn => l.text("已撤下","Offline","公開停止中","已撤下"),
                            MyPostStatus::Scheduled => l.scheduled_label(),
                        };
                        let live = row.status == MyPostStatus::Published;
                        let name = if row.title.trim().is_empty() { &row.slug } else { &row.title };
                        let date = row.published_at.as_deref().unwrap_or(&row.created_at);
                        let day = date.get(..10).unwrap_or(date);
                        let views = l.text("次浏览", if row.views==1 {"view"} else {"views"}, "回閲覧", "次瀏覽");
                        let at = row.scheduled_at.as_deref();
                        view!{
                            <li>
                                <div class="directory-name">
                                    {if live {
                                        view!{<a href=l.path(&article_path(&row.slug))><bdi>{name.as_str()}</bdi></a>}.into_any()
                                    } else {
                                        view!{<strong><bdi>{name.as_str()}</bdi></strong>}.into_any()
                                    }}
                                    <div class="meta">
                                        <span>{status}</span>
                                        {(live && row.has_draft).then(||view!{<span>{edits}</span>})}
                                        <time datetime=day>{day}</time>
                                        {row.category.as_ref().map(|t|view!{<span>{l.term_name(t)}</span>})}
                                        {row.reading_time.map(|n|view!{<span>{n}" "{minutes}</span>})}
                                        <span>{row.views}" "{views}</span>
                                    </div>
                                    {at.map(|time|view!{
                                        <div class="meta">
                                            {(row.status!=MyPostStatus::Scheduled).then(||l.scheduled_label())}
                                            {schedule::stamp(time)}
                                        </div>
                                    })}
                                </div>
                                {(staff && (row.post_id.is_some() || row.has_draft)).then(||{
                                    let route = if row.has_draft {"drafts"} else {"posts"};
                                    view!{<a class="secondary" href=l.path(&format!("/admin/{route}/{}/edit",row.slug))
                                        aria-label=format!("{edit} · {name}")>{edit}</a>}
                                })}
                            </li>
                        }
                    }).collect_view()}
                </ul>
                <div inner_html=pagination(l,path,page,i64::from(page)<list.total_pages)></div>
            </section>
        }.to_html();
        self.document(&list_path(path, page), title(l), Scope::Admin, content)
    }
}
