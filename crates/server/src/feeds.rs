//! Public discovery documents. The origin comes from site configuration.

use std::fmt::Write;

use rosetta_database::{Kind, Post, TermCount, calendar::YearCount};
use rosetta_web::{LANGUAGES, Lang, article_path, filtered_path, localize};
use time::{
    OffsetDateTime, PrimitiveDateTime, format_description::well_known::Rfc2822,
    macros::format_description,
};

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            // XML 1.0 excludes these even as numeric entities.
            '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}' => {}
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn rss_date(utc: &str) -> Option<OffsetDateTime> {
    let timestamp = PrimitiveDateTime::parse(
        utc,
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    )
    .ok()?;
    Some(timestamp.assume_utc())
}

pub(super) fn seo_date(utc: &str) -> Option<String> {
    rss_date(utc)?
        .format(&time::format_description::well_known::Rfc3339)
        .ok()
}

pub(super) fn rss(
    base: &str,
    site: &str,
    posts: &[Post],
    lang: Lang,
    category: Option<&str>,
    tag: Option<&str>,
) -> String {
    let mut title = escape(site);
    let (code, _) = LANGUAGES[lang as usize];
    let language = lang.text("zh", "en", "ja", "zh-Hant");
    if lang != Lang::Zh {
        let _ = write!(title, " · {code}");
    }
    if let Some(slug) = category {
        let label = lang.text("分类", "Category", "カテゴリー", "分類");
        let _ = write!(title, " · {label} {}", escape(slug));
    }
    if let Some(slug) = tag {
        let label = lang.text("标签", "Tag", "タグ", "標籤");
        let _ = write!(title, " · {label} {}", escape(slug));
    }
    let channel_path = match (category, tag) {
        (None, None) => "/".to_owned(),
        (Some(slug), None) => format!("/categories/{slug}"),
        (None, Some(slug)) => format!("/tags/{slug}"),
        _ => filtered_path("/posts", category, tag),
    };
    let latest = lang.text("最新文章", "Latest posts", "最新記事", "最新文章");
    let link = escape(&lang.path(&channel_path));
    let feed = escape(&lang.rss(category, tag));
    let base = escape(base);
    let mut built = OffsetDateTime::now_utc();
    let mut xml = format!(
        r#"{XML}<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
<title>{title}</title>
<link>{base}{link}</link>
<description>{title} · {latest}</description>
<language>{language}</language>
<atom:link href="{base}{feed}" rel="self" type="application/rss+xml"/>
"#
    );
    for post in posts {
        let link = format!("{base}{}", escape(&lang.path(&article_path(&post.slug))));
        // RSS readers may interpret an item's description as HTML after decoding XML.
        let excerpt = escape(&escape(&post.body));
        let _ = writeln!(
            xml,
            r#"<item><title>{}</title><link>{link}</link><guid isPermaLink="true">{link}</guid><description>{excerpt}</description>"#,
            escape(&post.title)
        );
        if let Some(timestamp) = rss_date(&post.published_at)
            && let Ok(date) = timestamp.format(&Rfc2822)
        {
            built = built.max(timestamp);
            let _ = writeln!(xml, "<pubDate>{date}</pubDate>");
        }
        xml.push_str("</item>\n");
    }
    if let Ok(date) = built.format(&Rfc2822) {
        let _ = writeln!(xml, "<lastBuildDate>{date}</lastBuildDate>");
    }
    xml.push_str("</channel>\n</rss>\n");
    xml
}

fn sitemap_urls(xml: &mut String, base: &str, path: &str, metadata: &str) {
    let urls = LANGUAGES.map(|(prefix, lang)| {
        let href = format!("{base}{}", localize(prefix, path));
        (lang, escape(&href))
    });
    let mut alternates = String::new();
    for (lang, href) in &urls {
        let _ = writeln!(
            alternates,
            r#"<xhtml:link rel="alternate" hreflang="{lang}" href="{href}"/>"#
        );
    }
    let _ = writeln!(
        alternates,
        r#"<xhtml:link rel="alternate" hreflang="x-default" href="{}"/>"#,
        escape(&format!("{base}{path}"))
    );
    for (_, href) in urls {
        let _ = writeln!(xml, "<url><loc>{href}</loc>\n{metadata}{alternates}</url>");
    }
}

pub(super) struct Sitemap<'a> {
    base: &'a str,
    xml: String,
}

impl<'a> Sitemap<'a> {
    pub fn new(base: &'a str) -> Self {
        let xml = format!(
            r#"{XML}<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">
"#
        );
        Self { base, xml }
    }
    fn add(&mut self, path: &str) {
        sitemap_urls(&mut self.xml, self.base, path, "");
    }
    pub fn seo_post(&mut self, slug: &str, modified: &str) {
        let mut metadata = String::new();
        if let Some(when) = seo_date(modified) {
            let _ = writeln!(metadata, "<lastmod>{when}</lastmod>");
        }
        metadata.push_str("<changefreq>weekly</changefreq><priority>0.8</priority>\n");
        sitemap_urls(&mut self.xml, self.base, &article_path(slug), &metadata);
    }
    pub fn seo_terms(&mut self, kind: Kind, terms: &[TermCount]) {
        let metadata = match kind {
            Kind::Category => "<changefreq>weekly</changefreq><priority>0.6</priority>\n",
            Kind::Tag => "<changefreq>monthly</changefreq><priority>0.5</priority>\n",
        };
        for row in terms {
            let path = format!("{}/{}", kind.path(), row.term.slug);
            sitemap_urls(&mut self.xml, self.base, &path, metadata);
        }
    }
    pub fn pages(&mut self, years: &[YearCount]) {
        for path in ["/", "/posts", "/posts/hot", "/authors", "/archive"] {
            self.add(path);
        }
        for row in years {
            let path = format!("/archive/{:04}", row.year);
            self.add(&path);
            for month in &row.months {
                self.add(&format!("{path}/{:02}", month.month));
            }
        }
    }
    pub fn taxonomies(
        &mut self,
        categories: &[TermCount],
        tags: &[TermCount],
        series: &[rosetta_database::SeriesCount],
        authors: &[(i64, String)],
    ) {
        for (kind, terms) in [(Kind::Category, categories), (Kind::Tag, tags)] {
            if !terms.is_empty() {
                self.add(kind.path());
            }
            for row in terms {
                self.add(&format!("{}/{}", kind.path(), row.term.slug));
            }
        }
        if !series.is_empty() {
            self.add("/series");
        }
        for row in series {
            self.add(&format!("/series/{}", row.series.slug));
        }
        for (id, username) in authors {
            self.add(&rosetta_web::author_path(*id, username));
        }
    }
    pub fn post(&mut self, slug: &str) {
        self.add(&article_path(slug));
    }
    pub fn finish(mut self) -> String {
        self.xml.push_str("</urlset>\n");
        self.xml
    }
}

pub(crate) fn robots(base: &str, sitemap: bool) -> String {
    let mut text = String::from("User-agent: *\nAllow: /\nDisallow: /api/\n");
    for (prefix, _) in LANGUAGES {
        // Cover both the dashboard itself and its descendants.
        let path = localize(prefix, "/admin");
        let _ = writeln!(text, "Disallow: {path}$\nDisallow: {path}/");
    }
    if sitemap {
        let _ = writeln!(text, "\nSitemap: {base}/sitemap.xml");
    }
    text
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use roxmltree::Document;

    use super::*;

    const BASE: &str = "https://example.test:8443";

    fn post() -> Post {
        Post {
            generation: 0,
            is_pinned: false,
            withdrawn: false,
            slug: "first-post".into(),
            title: "标题 < & > \u{0}«🌱»".into(),
            body: "<em>hello</em> ]]> &\u{b}\u{ffff}\n世界".into(),
            published_at: "2024-02-29 13:14:15".into(),
            word_count: 3,
            category: None,
            tags: vec![],
            series_id: None,
            series_order: 0,
        }
    }

    #[test]
    fn rss_round_trips_titles_and_keeps_user_markup_inert_in_readers() {
        let site = r#"Blog & <news> "A" 'B'"#;
        let xml = rss(BASE, site, &[post()], Lang::Zh, None, None);
        let doc = Document::parse(&xml).unwrap();
        let channel = doc.root_element().first_element_child().unwrap();
        assert_eq!(channel.first_element_child().unwrap().text(), Some(site));
        let atom = channel
            .children()
            .find(|node| node.has_tag_name(("http://www.w3.org/2005/Atom", "link")))
            .unwrap();
        assert_eq!(atom.attribute("rel"), Some("self"));
        assert_eq!(
            atom.attribute("href"),
            Some("https://example.test:8443/rss.xml")
        );

        let item = channel.children().find(|n| n.has_tag_name("item")).unwrap();
        let field = |name: &str| {
            item.children()
                .find(|node| node.has_tag_name(name))
                .unwrap()
                .text()
                .unwrap()
        };
        assert_eq!(field("title"), "标题 < & > «🌱»");
        assert_eq!(field("link"), "https://example.test:8443/posts/first-post");
        assert_eq!(field("guid"), field("link"));
        assert_eq!(field("pubDate"), "Thu, 29 Feb 2024 13:14:15 +0000");
        assert_eq!(
            field("description"),
            "&lt;em&gt;hello&lt;/em&gt; ]]&gt; &amp;\n世界"
        );
    }

    #[test]
    fn invalid_publication_date_omits_only_optional_date() {
        let mut post = post();
        post.published_at = "2025-02-29 12:00:00".into();
        let xml = rss(BASE, "Rosetta", &[post], Lang::Zh, None, None);
        let doc = Document::parse(&xml).unwrap();
        assert!(doc.descendants().any(|node| node.has_tag_name("item")));
        assert!(!doc.descendants().any(|node| node.has_tag_name("pubDate")));
    }

    #[test]
    fn sitemap_lists_every_variant_once_with_reciprocal_alternates() {
        use rosetta_database::{Term, calendar::MonthCount};
        let terms = [TermCount {
            term: Term {
                slug: "field".into(),
                ..Term::default()
            },
            count: 1,
        }];
        let years = [YearCount {
            year: 2024,
            count: 1,
            months: vec![MonthCount { month: 2, count: 1 }],
        }];
        let mut map = Sitemap::new(BASE);
        map.pages(&years);
        map.taxonomies(&terms, &terms, &[], &[]);
        map.post(&post().slug);
        let xml = map.finish();
        let doc = Document::parse(&xml).unwrap();
        let mut locations = HashSet::new();
        for url in doc.root_element().children().filter(|n| n.is_element()) {
            let loc = url.first_element_child().unwrap().text().unwrap();
            assert!(locations.insert(loc), "duplicate URL {loc}");
            let alts: Vec<_> = url
                .children()
                .filter(|n| n.has_tag_name(("http://www.w3.org/1999/xhtml", "link")))
                .map(|link| {
                    assert_eq!(link.attribute("rel"), Some("alternate"));
                    (
                        link.attribute("hreflang").unwrap(),
                        link.attribute("href").unwrap(),
                    )
                })
                .collect();
            assert_eq!(alts.len(), 5);
            assert!(alts.iter().any(|(_, href)| *href == loc));
            let path = loc.strip_prefix(BASE).unwrap();
            let path = ["/en", "/ja", "/zh_Hant"]
                .iter()
                .find_map(|prefix| path.strip_prefix(prefix))
                .unwrap_or(path);
            let path = if path == "/" { "" } else { path };
            for (lang, prefix) in [
                ("zh-CN", ""),
                ("en", "/en"),
                ("ja", "/ja"),
                ("zh-Hant", "/zh_Hant"),
                ("x-default", ""),
            ] {
                let slash = if prefix.is_empty() && path.is_empty() {
                    "/"
                } else {
                    ""
                };
                let expected = format!("{BASE}{prefix}{path}{slash}");
                assert!(alts.contains(&(lang, expected.as_str())));
            }
        }
        assert_eq!(locations.len(), 48);
        assert!(locations.contains("https://example.test:8443/en/posts/hot"));
        assert!(locations.contains("https://example.test:8443/en/authors"));
        assert!(locations.contains("https://example.test:8443/ja/archive/2024/02"));
        assert!(locations.contains("https://example.test:8443/en/categories/field"));
        assert!(locations.contains("https://example.test:8443/tags/field"));
        assert!(locations.contains("https://example.test:8443/zh_Hant/posts/first-post"));
    }

    #[test]
    fn robots_keeps_noindex_pages_crawlable() {
        let text = robots(BASE, true);
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(text.matches("Disallow: /api/").count(), 1);
        for prefix in ["", "/en", "/ja", "/zh_Hant"] {
            assert!(lines.contains(&format!("Disallow: {prefix}/admin/").as_str()));
            assert!(lines.contains(&format!("Disallow: {prefix}/admin$").as_str()));
        }
        assert_eq!(text.matches("Disallow: ").count(), 9);
        assert!(lines.contains(&"Sitemap: https://example.test:8443/sitemap.xml"));
    }
}
