//! Server-rendered pages. User text is escaped by Leptos. Only sanitized
//! Markdown and fragments produced by the views below are inserted as HTML.
#![forbid(unsafe_code)]

pub mod activities;
mod admin;
pub mod announcements;
mod authors;
pub mod content_types;
pub mod friend_links;
pub mod guestbook;
pub mod navigation;
pub mod oobe;
pub mod pages;
pub mod plugins;
pub mod search_placeholders;
pub mod sponsors;
pub mod themes;
pub mod voting;
pub mod webhooks;
pub use authors::path as author_path;
mod batch;
pub use batch::{BatchPage, BatchReview};
pub mod admin_tools;
pub mod audit_logs;
mod calendar;
pub mod docs;
mod drafts;
mod favorites;
pub use favorites::favorites_path;
mod comments;
pub use comments::posting::Posting;
pub use comments::reactions::{DiscussionActions, reaction_path};
mod moderation;
mod reports;
pub use moderation::{MODERATION, ModerationView, moderation_path};
pub use reports::{REPORTS, report_notice, report_path};
pub mod gallery;
pub mod hero;
mod history;
pub mod import_export;
mod likes;
mod media;
mod messages;
mod my_posts;
pub use messages::{MESSAGES, message_path};
mod notifications;
pub use likes::{ArticleActions, count as like_count};
pub use notifications::{NOTIFICATIONS, notifications_path};
mod hot;
pub mod monitoring;
pub mod performance;
mod public;
mod revisions;
mod schedule;
mod series;
pub mod shortcodes;
mod terms;
mod titles;
mod trash;
pub use trash::trash_path;
mod password_reset;
pub use password_reset::{reset_done, reset_notice};
mod register;
pub use register::password_hint;
mod users;
pub use users::{Directory, SettingsNotice};

pub use admin::{Credentials, Draft};
pub use drafts::ServerDraft;
use leptos::prelude::*;
pub use public::PostFilters;
use pulldown_cmark::{Options, Parser, html::push_html};
pub use revisions::{Comparison, SelectedRevision};
use rosetta_database::{
    Kind, Post, PostAuthor, Series, SeriesChapter, SeriesCount, Term, TermCount,
};
pub use series::SeriesForm;
use std::sync::LazyLock;
pub use terms::TermForm;

/// Shared by HTML and the HTTP router, including relative JS and WASM imports.
pub const ASSET_PATH: &str = env!("ROSETTA_ASSET_PATH");

// Tachys emits textarea children verbatim. The parser also discards one initial newline.
fn textarea_value(body: &str) -> String {
    let mut value = String::from("\n");
    if !body.is_empty() {
        value.push_str(&body.to_html());
    }
    value
}

pub const LANGUAGES: [(&str, &str); 4] = [
    ("zh", "zh-CN"),
    ("en", "en"),
    ("ja", "ja"),
    ("zh_Hant", "zh-Hant"),
];
const NAMES: [&str; 4] = ["简体中文", "English", "日本語", "繁體中文"];

pub fn localize(prefix: &str, path: &str) -> String {
    match (prefix, path) {
        ("zh" | "", _) => path.to_owned(),
        (_, "/") => format!("/{prefix}"),
        _ => format!("/{prefix}{path}"),
    }
}

pub fn markdown(body: &str) -> String {
    static CLEANER: LazyLock<ammonia::Builder<'static>> = LazyLock::new(ammonia::Builder::default);
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut html = String::with_capacity(body.len());
    push_html(&mut html, Parser::new_ext(body, options));
    CLEANER.clean(&html).to_string()
}

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Hash)]
pub enum Lang {
    #[default]
    Zh,
    En,
    Ja,
    Hant,
}

impl Lang {
    pub const ALL: [Self; 4] = [Self::Zh, Self::En, Self::Ja, Self::Hant];

    pub fn path(self, path: &str) -> String {
        localize(LANGUAGES[self as usize].0, path)
    }

    pub fn text<'a>(self, zh: &'a str, en: &'a str, ja: &'a str, hant: &'a str) -> &'a str {
        [zh, en, ja, hant][self as usize]
    }

    /// Use the primary name when a translation is absent.
    pub fn term_name(self, term: &Term) -> &str {
        let label = self.text(&term.name, &term.name_en, &term.name_ja, &term.name_zh_hant);
        if label.is_empty() { &term.name } else { label }
    }

    fn directory_name(self, kind: Kind) -> &'static str {
        match kind {
            Kind::Category => self.text("分类", "Categories", "カテゴリー", "分類"),
            Kind::Tag => self.text("标签", "Tags", "タグ", "標籤"),
        }
    }

    /// Use the same parameter order in discovery links and the feed's Atom self link.
    pub fn rss(self, category: Option<&str>, tag: Option<&str>) -> String {
        let mut path = filtered_path("/rss.xml", category, tag);
        if self != Self::Zh {
            path.push_str(if path.contains('?') {
                "&lang="
            } else {
                "?lang="
            });
            path.push_str(LANGUAGES[self as usize].0);
        }
        path
    }
}

/// The original single-segment URL now serves the ranking.
pub const HOT_ARTICLE: &str = "/posts/slug/hot";

pub fn article_path(slug: &str) -> String {
    if slug == "hot" {
        HOT_ARTICLE.to_owned()
    } else {
        format!("/posts/{slug}")
    }
}

/// Slugs are validated URL components. Renderers escape the completed URL once.
pub fn filtered_path(path: &str, category: Option<&str>, tag: Option<&str>) -> String {
    match (category, tag) {
        (None, None) => path.into(),
        (Some(c), None) => format!("{path}?category={c}"),
        (None, Some(t)) => format!("{path}?tag={t}"),
        (Some(c), Some(t)) => format!("{path}?category={c}&tag={t}"),
    }
}

#[derive(Clone, Copy)]
pub struct Page<'a> {
    pub base: &'a str,
    pub site: &'a str,
    pub lang: Lang,
    pub show_rss: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Scope<'a> {
    Public,
    Article(&'a PostAuthor),
    Preview,
    Account,
    Admin,
    Editor,
}

impl Page<'_> {
    fn document(self, path: &str, title: &str, scope: Scope<'_>, content: String) -> String {
        self.document_with_links(path, title, scope, content, None, path)
    }

    fn document_with_links(
        self,
        path: &str,
        title: &str,
        scope: Scope<'_>,
        content: String,
        feed: Option<&str>,
        switch_path: &str,
    ) -> String {
        let Self {
            site,
            base,
            lang,
            show_rss,
        } = self;
        let code = LANGUAGES[lang as usize].1;
        let brand = if scope == Scope::Account {
            "Rosetta"
        } else {
            site
        };
        let heading = if title == site {
            site.into()
        } else {
            format!("{title} · {site}")
        };
        let canonical = format!("{base}{}", lang.path(path));
        let alternate = LANGUAGES
            .into_iter()
            .map(|(prefix, label)| {
                let url = format!("{base}{}", localize(prefix, path));
                view! { <link rel="alternate" hreflang=label href=url/> }
            })
            .collect_view();
        let links = Lang::ALL
            .into_iter()
            .map(|l| {
                view! { <a lang=LANGUAGES[l as usize].1 href=l.path(switch_path)
                aria-current=(l == lang).then_some("page")>{NAMES[l as usize]}</a> }
            })
            .collect_view();
        let public = matches!(scope, Scope::Public | Scope::Article(_));
        let admin = matches!(scope, Scope::Admin | Scope::Editor);
        let layout = match scope {
            Scope::Account => "account",
            Scope::Public | Scope::Article(_) | Scope::Preview => "public",
            _ => "admin",
        };
        let posts = lang.text("文章", "Posts", "記事", "文章");
        let dashboard = lang.text("管理", "Manage", "管理", "管理");
        let signout = lang.text("退出登录", "Sign out", "ログアウト", "登出");
        let language = lang.text("切换语言", "Language", "言語", "切換語言");
        let home = lang.text("首页", "Home", "ホーム", "首頁");
        let html = view! {
            <html lang=code data-layout=layout>
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <title>{heading}</title>
                <link rel="icon" type="image/png" href=format!("{ASSET_PATH}/rosetta.png")/>
                <link rel="stylesheet" href=format!("{ASSET_PATH}/site.css")/>
                {(layout == "public").then(|| view! {
                    <link rel="stylesheet" href=lang.path("/settings/palette.css")/>
                })}
                {public.then(|| view! {
                    <link rel="canonical" href=canonical.clone()/>
                    {alternate}
                    <link rel="alternate" hreflang="x-default" href=format!("{base}{path}")/>
                    {show_rss.then(|| view! {
                        <link rel="alternate" type="application/rss+xml" href=lang.rss(None, None) title=site/>
                    })}
                    {feed.filter(|_| show_rss).map(|href| view! {
                        <link rel="alternate" type="application/rss+xml" href=href title=title/>
                    })}
                    {leptos::html::meta().attr("property", "og:url").content(canonical)}
                    {leptos::html::meta().attr("property", "og:title").content(title)}
                })}
                {if let Scope::Article(a) = scope {
                    let person = format!("{base}{}", lang.path(&authors::path(a.id, &a.username)));
                    Some(view! {
                        <meta name="author" content=public::author_name(a)/>
                        {leptos::html::meta().attr("property", "article:author").content(person)}
                    })
                } else { None }}
                {(!public).then(|| view! {
                    <meta name="robots" content="noindex, follow"/>
                })}
                {admin.then(|| view! {
                    <script type="module" src=format!("{ASSET_PATH}/start.js")></script>
                })}
            </head>
            <body>
            <header><div class="bar">
                <a class="brand" href=lang.path("/")>
                    <img src="/assets/rosetta.png" width="32" height="32" alt=""/>
                    <span>{brand}</span>
                </a>
                <nav>
                    {(path == "/login").then(|| register::links(lang))}
                    {matches!(scope, Scope::Public | Scope::Article(_) | Scope::Preview).then(|| view! {
                        <a href=lang.path("/posts")>{posts}</a>
                        <a href=lang.path("/search")>{lang.text("搜索","Search","検索","搜尋")}</a>
                        <a href=lang.path(activities::PUBLIC)>{lang.text("动态","Activity","タイムライン","動態")}</a>
                        <a href=lang.path("/gallery")>{lang.text("图库","Gallery","ギャラリー","圖庫")}</a>
                        <a href=lang.path("/about")>{lang.text("关于","About","このサイトについて","關於")}</a>
                        <a href=lang.path("/friends")>{lang.text("友链","Friends","相互リンク","友鏈")}</a>
                        <a href=lang.path("/sponsor")>{lang.text("赞助","Support","応援","贊助")}</a>
                        <a href=lang.path("/settings")>{lang.text("显示偏好","Display","表示設定","顯示偏好")}</a>
                        <a href=lang.path("/admin")>{dashboard}</a>
                    })}
                    {admin.then(|| view! {
                        <a href=lang.path("/")>{home}</a>
                        <a href=lang.path(hero::PATH)>{lang.text("轮播","Slides","スライド","輪播")}</a>
                        <a href=lang.path(pages::PATH)>{lang.text("独立页","Pages","固定ページ","獨立頁")}</a>
                        <a href=lang.path(pages::site::SETTINGS)>{pages::site::title(lang)}</a>
                        <a href=lang.path(pages::site::SEO)>"SEO"</a>
                        <a href=lang.path(content_types::PATH)>{lang.text("内容类型","Content types","コンテンツタイプ","內容類型")}</a>
                        <a href=lang.path(activities::ADMIN)>{lang.text("动态","Activity","タイムライン","動態")}</a>
                        <a href=lang.path(voting::PATH)>{lang.text("投票","Polls","投票","投票")}</a>
                        <a href=lang.path(themes::PATH)>{lang.text("主题","Themes","テーマ","主題")}</a>
                        <a href=lang.path(webhooks::PATH)>"Webhooks"</a>
                        <a href=lang.path(plugins::PATH)>{lang.text("插件","Plugins","プラグイン","外掛")}</a>
                        <a href=lang.path(announcements::PATH)>{lang.text("公告","Notices","お知らせ","公告")}</a>
                        <a href=lang.path("/admin/system/search-placeholders")>{lang.text("搜索占位符","Search placeholders","検索ヒント","搜尋預留文字")}</a>
                        <a href=lang.path("/admin/system/friendlinks")>{lang.text("友链","Friend links","相互リンク","友鏈")}</a>
                        <a href=lang.path("/admin/system/navigation")>{lang.text("导航","Navigation","ナビゲーション","導覽")}</a>
                        <a href=lang.path(performance::PATH)>{lang.text("工具","Tools","ツール","工具")}</a>
                        <a href=lang.path(docs::PATH)>{lang.text("开发文档","Developer guides","開発ガイド","開發文件")}</a>
                        <a href=lang.path(admin_tools::CACHE)>{lang.text("缓存","Cache","キャッシュ","快取")}</a>
                        <a href=lang.path(import_export::PATH)>{import_export::title(lang)}</a>
                        <form method="post" action=lang.path("/logout")><button class="plain">{signout}</button></form>
                    })}
                    <details class="locale">
                        <summary aria-label=language>
                            <svg viewBox="0 0 24 24" width="19" height="19" aria-hidden="true">
                                <circle cx="12" cy="12" r="10"/>
                                <ellipse cx="12" cy="12" rx="4" ry="10"/>
                                <path d="M2 12h20"/>
                            </svg>
                            <span>{NAMES[lang as usize]}</span>
                        </summary>
                        <div>{links}</div>
                    </details>
                </nav>
            </div></header>
            <main inner_html=content></main>
            <footer>
                <span>"Rosetta"</span>
                {public.then(|| view! {
                    <a href=lang.path("/series")>{lang.text("文章系列","Article series","記事シリーズ","文章系列")}</a>
                    {show_rss.then(|| view! { <a href=lang.rss(None, None)>"RSS"</a> })}
                })}
            </footer>
            </body>
            </html>
        }.to_html();
        format!("<!doctype html>{html}")
    }

    pub fn missing(self) -> String {
        let title = self.lang.text(
            "页面不存在",
            "Page not found",
            "ページが見つかりません",
            "頁面不存在",
        );
        self.read_error(404, title)
    }

    pub fn read_error(self, status: u16, title: &str) -> String {
        let back = self
            .lang
            .text("返回首页", "Back home", "ホームへ戻る", "回到首頁");
        let inner = view! { <section class="empty"><strong>{status}</strong><h1>{title}</h1>
        <a href=self.lang.path("/")>{back}</a></section> }
        .to_html();
        self.document("/", title, Scope::Account, inner)
    }
}

pub fn list_path(path: &str, page: u32) -> String {
    if page < 2 {
        path.into()
    } else {
        let separator = if path.contains('?') { '&' } else { '?' };
        format!("{path}{separator}page={page}")
    }
}

fn pagination(lang: Lang, path: &str, page: u32, more: bool) -> String {
    let prev = lang.text("上一页", "Newer", "前へ", "上一頁");
    let next = lang.text("下一页", "Older", "次へ", "下一頁");
    view! { <div class="pagination">
        {(page > 1).then(|| view! { <a rel="prev" href=lang.path(&list_path(path, page-1))>{prev}</a> })}
        {more.then(|| view! { <a rel="next" href=lang.path(&list_path(path,page+1))>{next}</a> })}
    </div> }.to_html()
}

fn date(post: &Post) -> &str {
    post.published_at.get(..10).unwrap_or(&post.published_at)
}
