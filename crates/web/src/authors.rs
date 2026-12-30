//! Directory and profile pages share only the public author fields.
use super::*;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rosetta_database::{Author, AuthorCard};

const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

const EMAIL: &AsciiSet = &SEGMENT.remove(b'@').remove(b'+');

pub(super) fn label(l: Lang) -> &'static str {
    l.text("作者", "Authors", "著者", "作者")
}

pub fn path(id: i64, name: &str) -> String {
    // Browsers normalize even percent-encoded dot segments before navigation.
    if matches!(name, "." | "..") {
        format!("/authors/id/{id}")
    } else {
        format!("/authors/{}", utf8_percent_encode(name, SEGMENT))
    }
}

fn count(l: Lang, n: i64) -> String {
    let unit = l.text(
        " 篇文章",
        if n == 1 { " post" } else { " posts" },
        " 件の記事",
        " 篇文章",
    );
    format!("{n}{unit}")
}

pub(super) fn banner(url: Option<&str>) -> impl IntoView {
    url.filter(|s| rosetta_database::ProfileImage::Cover.matches(s))
        .map(|src| {
            view! {
                <img class="author-cover" src=src.to_owned() alt="" referrerpolicy="no-referrer"/>
            }
        })
}

pub(super) fn portrait(name: &str, url: Option<&str>) -> impl IntoView {
    if let Some(src) = url.filter(|s| rosetta_database::is_local_avatar(s)) {
        return view! {
            <img class="author-initial portrait" src=src.to_owned() alt="" width="88" height="88" referrerpolicy="no-referrer"/>
        }.into_any();
    }
    let letter = name
        .chars()
        .next()
        .unwrap_or('·')
        .to_uppercase()
        .to_string();
    view! { <span class="author-initial" aria-hidden="true">{letter}</span> }.into_any()
}

fn contacts(l: Lang, a: &Author) -> impl IntoView {
    let email = a.email.as_deref().filter(|v| v.contains('@'));
    let visible = email.is_some() || a.website.is_some() || a.github.is_some();
    visible.then(||view! {
        <div class="author-contacts">
            {a.website.as_deref().map(|url|view!{
                <a href=url rel="me nofollow noreferrer">{l.text("个人网站","Website","ウェブサイト","個人網站")}" ↗"</a>
            })}
            {a.github.as_deref().map(|url|view!{
                <a href=url rel="me nofollow noreferrer">"GitHub ↗"</a>
            })}
            {email.map(|address|{
                let href=format!("mailto:{}",utf8_percent_encode(address,EMAIL));
                view!{<a href=href>{l.text("邮箱","Email","メール","電子郵件")}</a>}
            })}
        </div>
    })
}

fn comment_path(id: i64, public: bool) -> String {
    let suffix = if public { "?public=true" } else { "" };
    format!("/authors/id/{id}/comments{suffix}")
}

fn contributions(l: Lang) -> &'static str {
    l.text(
        "已发表的评论",
        "Published comments",
        "公開コメント",
        "已發表的評論",
    )
}

impl Page<'_> {
    pub fn authors(self, authors: &[AuthorCard], page: u32, more: bool) -> String {
        let l = self.lang;
        let title = label(l);
        let items=authors.iter().map(|a|{
            let name=a.nickname.as_deref().unwrap_or(&a.username);
            let href=l.path(&path(a.id,&a.username));
            let latest=a.last_published_at.get(..10).unwrap_or_default();
            view!{
                <li><a href=href>
                    {portrait(name, a.resolved_avatar_url.as_deref())}
                    <div>
                        <h2>{name}</h2>
                        {a.title.as_ref().map(|t|titles::badge(l,t))}
                        <small>{a.post_count.map(|n|format!("{} · ",count(l,n)))}<time datetime=latest>{latest}</time></small>
                        {a.bio.as_deref().map(|bio|view!{<p>{bio}</p>})}
                    </div>
                </a></li>
            }
        }).collect_view();
        let content=view!{
            <section class="index">
                <h1>{title}</h1>
                <div inner_html=public::sections(l,"/authors",None)></div>
                {authors.is_empty().then(||view!{<p>{l.text("还没有发布文章的公开作者。","No public authors have published yet.","公開中の記事がある著者はまだいません。","還沒有發佈文章的公開作者。")}</p>})}
                <ul class="author-list">{items}</ul>
                <div inner_html=pagination(l,"/authors",page,more)></div>
            </section>
        }.to_html();
        self.document(&list_path("/authors", page), title, Scope::Public, content)
    }

    pub fn author_comments(
        self,
        a: &Author,
        list: &rosetta_database::CommentPage<rosetta_database::Contribution>,
        public_view: bool,
    ) -> String {
        let l = self.lang;
        let name = a.nickname.as_deref().unwrap_or(&a.username);
        let back = path(a.id, &a.username) + if public_view { "?public=true" } else { "" };
        let route = comment_path(a.id, public_view);
        let title = format!("{} · {name}", contributions(l));
        let content=view!{
            <section class="manager members reading-history comment-list">
                <a class="back" href=l.path(&back)>"← "<bdi>{name}</bdi></a>
                <h1>{contributions(l)}</h1>
                {list.items.is_empty().then(||view!{<p class="sheet">{l.text("暂无公开评论。","No public comments yet.","公開コメントはまだありません。","暫無公開評論。")}</p>})}
                <ul>
                    {list.items.iter().map(|item|view!{
                        <li><div class="directory-name">
                            <a href=l.path(&format!("/comments/{}/all#comment-{}",item.post.slug,item.id))><bdi>{item.post.title.as_str()}</bdi></a>
                            {comments::text_body(&item.content,&item.created_at)}
                        </div></li>
                    }).collect_view()}
                </ul>
                <div inner_html=pagination(l,&route,list.page as u32,list.page<list.total_pages)></div>
            </section>
        }.to_html();
        self.document(
            &list_path(&route, list.page as u32),
            &title,
            Scope::Preview,
            content,
        )
    }

    pub fn author(
        self,
        a: &Author,
        posts: &[Post],
        total: i64,
        page: u32,
        more: bool,
        public_view: bool,
    ) -> String {
        let l = self.lang;
        let name = a.nickname.as_deref().unwrap_or(&a.username);
        let canonical = path(a.id, &a.username);
        let route = if public_view {
            format!("{canonical}?public=true")
        } else {
            canonical.clone()
        };
        let scope = if a.privileged {
            Scope::Preview
        } else {
            Scope::Public
        };
        let title = format!("{name} · {}", label(l));
        let content=view!{
            <section class="index author">
                <a class="back" href=l.path("/authors")>"← "{label(l)}</a>
                {a.privileged.then(||view!{
                    <aside>
                        {if a.privacy.public_profile {l.text("本人和管理员可以查看隐藏项。","You and administrators can see hidden details.","本人と管理者には非公開の項目も表示されます。","本人和管理員可以查看隱藏項目。")}
                        else {l.text("此主页仅本人和管理员可见。","Only the author and administrators can see this page.","このページは本人と管理者にのみ表示されます。","此主頁僅本人和管理員可見。")}}
                        {a.privacy.public_profile.then(||view!{
                            <a href=l.path(&format!("{canonical}?public=true"))>{l.text("查看访客视图","View as visitor","訪問者として表示","查看訪客視圖")}</a>
                        })}
                    </aside>
                })}
                {banner(a.cover_image.as_deref())}
                <div class="author-heading">
                    {portrait(name, a.resolved_avatar_url.as_deref())}
                    <div>
                        <h1>{name}</h1>
                        {a.title.as_ref().map(|t|titles::badge(l,t))}
                        {a.nickname.as_ref().map(|_|view!{<small>"@"{a.username.as_str()}</small>})}
                    </div>
                </div>
                {a.bio.as_deref().map(|bio|view!{<p class="author-bio">{bio}</p>})}
                {contacts(l,a)}
                {a.can_message.then(||view!{<a class="secondary" href=l.path(&message_path(a.id,1))>{l.text("发私信","Send a message","メッセージを送る","傳送私訊")}</a>})}
                {a.comments_visible().then(||view!{<a class="secondary" href=l.path(&comment_path(a.id,public_view))>{contributions(l)}" →"</a>})}
                <h2 class="author-posts">{l.text("已发布文章","Published posts","公開記事","已發佈文章")}
                    {a.stats_visible().then(||view!{<small>{count(l,total)}</small>})}
                </h2>
                <div inner_html=public::cards(l,posts,false)></div>
                <div inner_html=pagination(l,&route,page,more)></div>
            </section>
        }.to_html();
        self.document_with_links(
            &list_path(&canonical, page),
            &title,
            scope,
            content,
            None,
            &list_path(&route, page),
        )
    }
}
