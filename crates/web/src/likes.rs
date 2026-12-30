//! Server-rendered totals, native actions and the private account list.
use super::*;
use rosetta_database::LikedPage;

#[derive(Default, Clone, Copy)]
pub struct ArticleActions<'a> {
    pub comments_open: bool,
    pub guest_comments: bool,
    pub comment_max: usize,
    pub count: i64,
    pub reader: Option<(&'a str, rosetta_database::ReaderState)>,
}

pub(super) fn title(l: Lang) -> &'static str {
    l.text("我的点赞", "Liked posts", "いいねした記事", "我的按讚")
}

fn remove(l: Lang) -> &'static str {
    l.text("取消点赞", "Unlike", "いいねを取り消す", "取消按讚")
}

pub fn count(l: Lang, n: i64) -> String {
    let label = l.text(
        "人点赞",
        if n == 1 { "like" } else { "likes" },
        "件のいいね",
        "人按讚",
    );
    format!("{n} {label}")
}

pub(super) fn retry_label(l: Lang) -> &'static str {
    l.text(
        "未能确认结果，请刷新页面。",
        "Could not confirm the change. Refresh the page.",
        "結果を確認できません。再読み込みしてください。",
        "無法確認結果，請重新整理頁面。",
    )
}

pub(super) fn controls(l: Lang, post: &Post, likes: ArticleActions<'_>) -> String {
    let label = l.text("点赞", "Like", "いいね", "按讚");
    let login = l.text(
        "登录后点赞",
        "Sign in to like",
        "ログインしていいね",
        "登入後按讚",
    );
    let retry = retry_label(l);
    view! {
        <div class="article-likes">
            {likes.reader.map(|(stamp,state)|view!{
                <form method="post" action=l.path("/account/likes") data-like-form=""
                    data-add=label data-remove=remove(l) data-error=retry>
                    <input type="hidden" name="slug" value=post.slug.as_str()/>
                    <input type="hidden" name="confirm" value=stamp/>
                    <input type="hidden" name="liked" value=(!state.liked).to_string()/>
                    <button type="submit" class="secondary" aria-pressed=state.liked.to_string()>
                        <span aria-hidden="true">"♥"</span><span>{if state.liked {remove(l)} else {label}}</span>
                    </button>
                </form>
            })}
            {likes.reader.is_none().then(||view!{<a class="secondary" href=l.path("/login")>{login}</a>})}
            <span class="muted" role="status" data-like-count="">{count(l,likes.count)}</span>
            <span class="error" role="alert"></span>
        </div>
    }.to_html()
}

impl Page<'_> {
    pub fn liked_posts(
        self,
        list: &LikedPage,
        page: u32,
        confirm: impl Fn(&Post) -> String,
    ) -> String {
        let l = self.lang;
        let path = "/account/likes";
        let empty = l.text(
            "还没有可显示的点赞文章。",
            "No liked posts to show yet.",
            "表示できる記事はありません。",
            "還沒有可顯示的按讚文章。",
        );
        let content=view!{
            <section class="manager members reading-history liked-posts">
                <a class="back" href=l.path("/account")>{users::account(l)}</a>
                <h1>{title(l)}<small>{list.total}</small></h1>
                {list.items.is_empty().then(||view!{<p class="sheet">{empty}</p>})}
                <ul>
                    {list.items.iter().map(|row|{
                        let p=&row.post;
                        let day=p.published_at.get(..10).unwrap_or(&p.published_at);
                        view!{
                            <li>
                                <div class="directory-name">
                                    <a href=l.path(&article_path(&p.slug))><bdi>{p.title.as_str()}</bdi></a>
                                    <div class="meta">
                                        <time datetime=day>{day}</time>
                                        {p.category.as_ref().map(|t|view!{<span>{l.term_name(t)}</span>})}
                                        <span>{count(l,row.likes_count)}</span>
                                    </div>
                                </div>
                                <form method="post" action=l.path(path)>
                                    <input type="hidden" name="slug" value=p.slug.as_str()/>
                                    <input type="hidden" name="confirm" value=confirm(p)/>
                                    <input type="hidden" name="liked" value="false"/>
                                    <input type="hidden" name="page" value=page.to_string()/>
                                    <button class="secondary" aria-label=format!("{} · {}",remove(l),p.title)>{remove(l)}</button>
                                </form>
                            </li>
                        }
                    }).collect_view()}
                </ul>
                <div inner_html=pagination(l,path,page,i64::from(page)<list.total_pages)></div>
            </section>
        }.to_html();
        self.document(path, title(l), Scope::Admin, content)
    }
}
