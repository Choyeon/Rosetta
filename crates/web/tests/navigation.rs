use rosetta_web::{Credentials, Draft, Lang, Page};

fn check_header(html: &str, lang: Lang, paths: &[&str], admin: bool) {
    let header = html
        .split_once("<header>")
        .unwrap()
        .1
        .split_once("</header>")
        .unwrap()
        .0;
    let (menu, languages) = header.split_once("<details").unwrap();
    let hrefs = menu
        .split("href=\"")
        .skip(1)
        .map(|link| link.split_once('"').unwrap().0)
        .collect::<Vec<_>>();
    let expected = std::iter::once("/")
        .chain(paths.iter().copied())
        .map(|path| lang.path(path))
        .collect::<Vec<_>>();
    assert_eq!(hrefs, expected);
    assert_eq!(menu.contains("<button"), admin);
    if admin {
        assert!(menu.contains(&format!(
            "method=\"post\" action=\"{}\"",
            lang.path("/logout")
        )));
    }
    assert!(languages.contains("<summary aria-label=\""));
    assert_eq!(languages.matches("<a ").count(), Lang::ALL.len());
    assert_eq!(languages.matches("aria-current=\"page\"").count(), 1);
    assert!(!header.contains("tabindex=") && !header.contains(" inert"));
}

#[test]
fn localized_header_keeps_navigation_and_controls_in_keyboard_order() {
    let public = [
        "/posts",
        "/search",
        "/activity",
        "/gallery",
        "/about",
        "/friends",
        "/sponsor",
        "/settings",
        "/admin",
    ];
    let admin = [
        "/",
        "/admin/content/hero",
        "/admin/content/pages",
        "/admin/system/settings",
        "/admin/tools/seo",
        "/admin/content/content-types",
        "/admin/interaction/activities",
        "/admin/interaction/polls",
        "/admin/system/themes",
        "/admin/system/webhooks",
        "/admin/system/plugins",
        "/admin/interaction/announcements",
        "/admin/system/search-placeholders",
        "/admin/system/friendlinks",
        "/admin/system/navigation",
        "/admin/tools/performance",
        "/admin/docs",
        "/admin/tools/cache",
        "/admin/tools/import-export",
    ];
    for lang in Lang::ALL {
        let page = Page {
            base: "https://example.test",
            site: "M90 Journal",
            lang,
            show_rss: true,
        };
        check_header(&page.listing(true, &[], 1, false), lang, &public, false);
        check_header(&page.about_editor("", false, false), lang, &admin, true);
        check_header(&page.editor(Draft::default()), lang, &admin, true);
        check_header(
            &page.account(true, "SQLite", Credentials::default()),
            lang,
            &[],
            false,
        );
        check_header(
            &page.account(false, "SQLite", Credentials::default()),
            lang,
            &["/register", "/forgot-password"],
            false,
        );
    }
}
