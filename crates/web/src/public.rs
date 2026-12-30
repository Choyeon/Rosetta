use super::*;
use rosetta_database::{AdjacentPosts, PostLink, RecommendationList, RecommendedPost, SiteStats};

#[derive(Default)]
pub struct PostFilters<'a> {
    pub categories: &'a [TermCount],
    pub tags: &'a [TermCount],
    pub category: Option<&'a str>,
    pub tag: Option<&'a str>,
}

impl PostFilters<'_> {
    fn render(&self, l: Lang) -> String {
        if self.categories.is_empty() && self.tags.is_empty() {
            return String::new();
        }
        let all = l.text("全部", "All", "すべて", "全部");
        let apply = l.text("筛选", "Filter", "絞り込む", "篩選");
        let clear = l.text("清除筛选", "Clear filters", "リセット", "清除篩選");
        let remove = l.text("移除", "Remove", "解除", "移除");
        let fields = [
            (
                Kind::Category,
                "category",
                self.categories,
                self.category,
                filtered_path("/posts", None, self.tag),
            ),
            (
                Kind::Tag,
                "tag",
                self.tags,
                self.tag,
                filtered_path("/posts", self.category, None),
            ),
        ];
        let mut links = Vec::new();
        let selectors = fields.into_iter().filter(|(_, _, rows, _, _)| !rows.is_empty())
            .map(|(kind, name, rows, selected, reset)| {
                let label = l.directory_name(kind);
                let options = rows.iter().map(|row| {
                    let term = &row.term;
                    let active = selected == Some(term.slug.as_str());
                    if active {
                        let text = format!("{label} · {}", l.term_name(term));
                        let accessible = format!("{remove} {text}");
                        links.push(view! { <a href=l.path(&reset) aria-label=accessible>{text}" ×"</a> });
                    }
                    view! { <option value=term.slug.as_str() selected=active>{l.term_name(term)}</option> }
                }).collect_view();
                view! { <label>{label}<select name=name><option value="">{all}</option>{options}</select></label> }
            }).collect_view();
        let active = !links.is_empty();
        view! {
            <form method="get" action=l.path("/posts") class="post-filters">
                {selectors}
                <button class="secondary" type="submit">{apply}</button>
                {active.then(||view! { <a href=l.path("/posts")>{clear}</a> })}
            </form>
            {active.then(||view! { <div class="topics">{links}</div> })}
        }
        .to_html()
    }
}

pub(super) fn sections(lang: Lang, active: &str, feed: Option<&str>) -> String {
    let links = [
        (
            "/posts",
            lang.text("全部文章", "All posts", "記事一覧", "全部文章"),
        ),
        ("/posts/hot", hot::title(lang)),
        (Kind::Category.path(), lang.directory_name(Kind::Category)),
        (Kind::Tag.path(), lang.directory_name(Kind::Tag)),
        ("/authors", authors::label(lang)),
        (
            "/archive",
            lang.text("归档", "Archive", "アーカイブ", "歸檔"),
        ),
    ]
    .into_iter()
    .map(|(path, title)| {
        view! {
            <a href=lang.path(path) aria-current=(path == active).then_some("page")>{title}</a>
        }
    })
    .collect_view();
    let label = lang.text("浏览文章", "Browse posts", "記事を探す", "瀏覽文章");
    view! {<nav class="sections" aria-label=label>
        {links}
        {feed.map(|url| view! { <a class="feed" href=url>"RSS ↗"</a> })}
    </nav>}
    .to_html()
}

fn topics(l: Lang, post: &Post) -> String {
    if post.category.is_none() && post.tags.is_empty() {
        return String::new();
    }
    let link = |kind: Kind, term: &Term| {
        let url = l.path(&format!("{}/{}", kind.path(), term.slug));
        let tag = kind == Kind::Tag;
        view! {
            <a href=url class=if tag { "tag" } else { "category" }>
                {if tag { "#" } else { "" }}{l.term_name(term).to_owned()}
            </a>
        }
    };
    view! {<div class="topics">
        {post.category.as_ref().map(|term|link(Kind::Category,term))}
        {post.tags.iter().map(|term|link(Kind::Tag,term)).collect_view()}
    </div>}
    .to_html()
}

pub(super) fn cards(lang: Lang, posts: &[Post], home: bool) -> String {
    let empty = lang.text(
        "还没有发布文章。",
        "No posts yet.",
        "まだ記事はありません。",
        "還沒有發佈文章。",
    );
    let read = lang.text("阅读全文", "Read more", "続きを読む", "閱讀全文");

    if posts.is_empty() {
        return view! {<p class="muted">{empty}</p>}.to_html();
    }
    posts.iter().enumerate().map(|(i,post)| {
            let link = lang.path(&article_path(&post.slug));
            let featured = home && i == 0;
            let excerpt = summary(&post.body);
            view! {
                <article class:featured=featured>
                    <time datetime=date(post)>{date(post)}</time>
                    <div>
                        <h2>{post.is_pinned.then(||view!{<small class="pin-label">{lang.text("置顶","Pinned","固定","置頂")}</small>})}<a href=link.clone()>{post.title.as_str()}</a></h2>
                        <p>{excerpt}</p>
                        <div inner_html=topics(lang, post)></div>
                        {featured.then(|| view! {<a class="read" href=link>{read}<span aria-hidden="true">" →"</span></a>})}
                    </div>
                </article>
            }
        }).collect_view().to_html()
}

fn recommended_reading(lang: Lang, posts: &[RecommendedPost]) -> String {
    let title = lang.text(
        "推荐阅读",
        "Recommended Reading",
        "おすすめの記事",
        "推薦閱讀",
    );
    let items = posts
        .iter()
        .map(|row| {
            let post = &row.post;
            let link = lang.path(&article_path(&post.slug));
            let day = date(post);
            view! {
                <li>
                    <time datetime=day>{day}</time>" · "{likes::count(lang,row.likes_count)}
                    <h3><a href=link><bdi>{post.title.as_str()}</bdi></a></h3>
                    <p>{summary(&post.body)}</p>
                    <div inner_html=topics(lang, post)></div>
                </li>
            }
        })
        .collect_view();
    view! {
        <section class="home-reading" aria-labelledby="home-recommended-title" data-editorial-section="recommended">
            <h2 id="home-recommended-title">{title}</h2>
            <ul>{items}</ul>
        </section>
    }.to_html()
}

impl Page<'_> {
    pub fn directory(self, kind: Kind, rows: &[TermCount]) -> String {
        let l = self.lang;
        let title = l.directory_name(kind);
        let empty = l.text(
            "这里暂时没有内容。",
            "Nothing here yet.",
            "まだ項目はありません。",
            "這裡暫時沒有內容。",
        );
        let items = rows.iter().map(|row| {
            let href = l.path(&format!("{}/{}", kind.path(), row.term.slug));
            view! {<li><a href=href><span>{l.term_name(&row.term)}</span><small>{row.count}</small></a></li>}
        }).collect_view();
        let content = view! {
            <section class="index">
                <h1>{title}</h1>
                <div inner_html=sections(l,kind.path(),None)></div>
                {rows.is_empty().then(||view! {<p class="muted">{empty}</p>})}
                <ul class="directory">{items}</ul>
            </section>
        }
        .to_html();
        self.document(kind.path(), title, Scope::Public, content)
    }

    pub fn archive(
        self,
        kind: Kind,
        row: &TermCount,
        posts: &[Post],
        page: u32,
        more: bool,
    ) -> String {
        let l = self.lang;
        let path = format!("{}/{}", kind.path(), row.term.slug);
        let feed = self.show_rss.then(|| match kind {
            Kind::Category => l.rss(Some(&row.term.slug), None),
            Kind::Tag => l.rss(None, Some(&row.term.slug)),
        });
        let title = l.term_name(&row.term);
        let heading = format!("{} · {title}", l.directory_name(kind));
        let content = view! {
            <section class="index">
                <h1>{title}<small>{row.count}</small></h1>
                <div inner_html=sections(l,kind.path(),feed.as_deref())></div>
                <div inner_html=cards(l,posts,false)></div>
                <div inner_html=pagination(l,&path,page,more)></div>
            </section>
        }
        .to_html();
        let current = list_path(&path, page);
        self.document_with_links(
            &current,
            &heading,
            Scope::Public,
            content,
            feed.as_deref(),
            &current,
        )
    }

    pub fn listing(self, home: bool, posts: &[Post], page: u32, more: bool) -> String {
        self.post_listing(home, posts, page, more, PostFilters::default())
    }

    pub fn home(self, list: &RecommendationList, stats: Option<SiteStats>) -> String {
        self.render_listing(
            Some(&list.items),
            stats,
            &list.latest,
            1,
            false,
            PostFilters::default(),
        )
    }

    pub fn post_listing(
        self,
        home: bool,
        posts: &[Post],
        page: u32,
        more: bool,
        filters: PostFilters<'_>,
    ) -> String {
        self.render_listing(home.then_some(&[]), None, posts, page, more, filters)
    }

    fn render_listing(
        self,
        reading: Option<&[RecommendedPost]>,
        stats: Option<SiteStats>,
        posts: &[Post],
        page: u32,
        more: bool,
        filters: PostFilters<'_>,
    ) -> String {
        let home = reading.is_some();
        let lang = self.lang;
        let title = if home {
            self.site
        } else {
            lang.text("全部文章", "All posts", "記事一覧", "全部文章")
        };
        let path = if home { "/" } else { "/posts" };
        let filtered = filtered_path(path, filters.category, filters.tag);
        let feed = (self.show_rss && (filters.category.is_some() || filters.tag.is_some()))
            .then(|| lang.rss(filters.category, filters.tag));
        let all = lang.text(
            "查看全部文章",
            "View all posts",
            "記事一覧へ",
            "查看全部文章",
        );
        let content = view! {
            <section class="index">
                <h1>{title}</h1>
                <div inner_html=sections(lang,path,feed.as_deref())></div>
                <div inner_html=filters.render(lang)></div>
                <div inner_html=cards(lang,posts,home)></div>
                {home.then(||view! {<a class="all" href=lang.path("/posts")>{all}" →"</a>})}
                {reading.filter(|items| !items.is_empty()).map(|items| view! { <div inner_html=recommended_reading(lang,items)></div> })}
                {stats.map(|s| view! {
                    <dl class="site-stats" aria-label=lang.text("站点统计", "Site statistics", "サイト統計", "站點統計")>
                        <div><dt>{lang.text("文章", "Posts", "記事", "文章")}</dt><dd>{s.total_posts}</dd></div>
                        <div><dt>{lang.text("分类", "Categories", "カテゴリー", "分類")}</dt><dd>{s.total_categories}</dd></div>
                        <div><dt>{lang.text("标签", "Tags", "タグ", "標籤")}</dt><dd>{s.total_tags}</dd></div>
                        <div><dt>{lang.text("总字数", "Characters", "総文字数", "總字數")}</dt><dd>{s.total_words}</dd></div>
                    </dl>
                })}
                {(!home).then(||view! {<div inner_html=pagination(lang,&filtered,page,more)></div>})}
            </section>
        }
        .to_html();
        self.document_with_links(
            &list_path(path, page),
            title,
            Scope::Public,
            content,
            feed.as_deref(),
            &list_path(&filtered, page),
        )
    }

    pub fn article(
        self,
        post: &Post,
        author: Option<&PostAuthor>,
        series: Option<&rosetta_database::SeriesBrief>,
        adjacent: &AdjacentPosts,
        related: &[PostLink],
        actions: ArticleActions<'_>,
    ) -> String {
        let lang = self.lang;
        let back = lang.text("全部文章", "All posts", "記事一覧", "全部文章");
        let unit = lang.text(" 字", " words", " 文字", " 字");
        let content = view! {
            <article class="reader">
                <a class="back" href=lang.path("/posts")>"← "{back}</a>
                <h1>{post.title.as_str()}</h1>
                {byline(lang, author)}
                <div class="meta"><time datetime=date(post)>{date(post)}</time>" · "{post.word_count}{unit}</div>
                <div inner_html=topics(lang,post)></div>
                <div class="prose" inner_html=markdown(&post.body)></div>
                {series.map(|book| series::chapter_navigation(lang, book))}
                <div class="article-actions">
                    <div inner_html=likes::controls(lang,post,actions)></div>
                    <div inner_html=favorites::controls(lang,post,actions)></div>
                </div>
                {comments::controls(lang,post,actions)}
                {post_navigation(lang, adjacent)}
                {related_posts(lang, related)}
                {actions.reader.map(|(stamp,_)| view! {
                    <script type="module" src=format!("{ASSET_PATH}/start.js")
                        data-view=post.slug.as_str() data-edition=stamp></script>
                })}
            </article>
        }.to_html();
        self.document(
            &article_path(&post.slug),
            &post.title,
            author.map_or(Scope::Public, Scope::Article),
            content,
        )
    }
}

fn related_posts(l: Lang, links: &[PostLink]) -> impl IntoView {
    let heading = l.text("相关文章", "Related posts", "関連記事", "相關文章");
    (!links.is_empty()).then(|| {
        view! {
            <section class="related-posts" aria-labelledby="related-heading">
                <h2 id="related-heading">{heading}</h2>
                <ol>
                    {links.iter().enumerate().map(|(i,p)| view! {
                        <li>
                            <a href=l.path(&article_path(&p.slug))>
                                <span aria-hidden="true">{format!("{:02}", i+1)}</span>
                                <bdi>{p.title.as_str()}</bdi>
                            </a>
                        </li>
                    }).collect_view()}
                </ol>
            </section>
        }
    })
}

fn post_navigation(l: Lang, pair: &AdjacentPosts) -> impl IntoView {
    let label = l.text(
        "文章翻页导航",
        "Post navigation",
        "記事ナビゲーション",
        "文章翻頁導航",
    );
    let previous = l.text("上一篇", "Previous", "前の記事", "上一篇");
    let next = l.text("下一篇", "Next", "次の記事", "下一篇");
    (pair.previous.is_some() || pair.next.is_some()).then(|| {
        view! {
            <nav class="post-navigation" aria-label=label>
                {pair.previous.as_ref().map(|p| view! {
                    <a rel="prev" href=l.path(&article_path(&p.slug))>
                        <span><span aria-hidden="true">"← "</span>{previous}</span>
                        <bdi>{p.title.as_str()}</bdi>
                    </a>
                })}
                {pair.next.as_ref().map(|p| view! {
                    <a rel="next" href=l.path(&article_path(&p.slug))>
                        <span>{next}<span aria-hidden="true">" →"</span></span>
                        <bdi>{p.title.as_str()}</bdi>
                    </a>
                })}
            </nav>
        }
    })
}

pub(super) fn author_name(a: &PostAuthor) -> &str {
    a.nickname
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or(&a.username)
}

fn byline(l: Lang, author: Option<&PostAuthor>) -> impl IntoView {
    let label = l.text("本文作者", "Author", "この記事の著者", "本文作者");
    let Some(a) = author else {
        return view! {
            <div class="byline anonymous" role="group" aria-label=label>
                {l.text("匿名", "Anonymous", "匿名", "匿名")}
            </div>
        }
        .into_any();
    };
    let name = author_name(a);
    let href = l.path(&authors::path(a.id, &a.username));
    view! {
        <div class="byline" role="group" aria-label=label>
            <a rel="author" href=href>
                {authors::portrait(name, a.resolved_avatar_url.as_deref())}
                <bdi>{name}</bdi>
            </a>
            {a.title.as_ref().map(|t| titles::badge(l, t))}
        </div>
    }
    .into_any()
}

pub(super) fn summary(body: &str) -> String {
    use pulldown_cmark::Event;
    let mut text = String::new();
    for event in Parser::new(body) {
        match event {
            Event::Text(s) | Event::Code(s) => text.push_str(&s),
            Event::End(_) | Event::SoftBreak | Event::HardBreak if !text.ends_with(' ') => {
                text.push(' ')
            }
            _ => {}
        }
    }
    text
}
