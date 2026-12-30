use rosetta_database::{Kind, Post, Term, TermCount};
use rosetta_web::{Credentials, Draft, Lang, Page, TermForm, markdown};

const PAGE: Page<'static> = Page {
    base: "https://example.test",
    site: "Island & Coast",
    lang: Lang::En,
    show_rss: true,
};

#[test]
fn editor_and_translator_keep_user_text_out_of_markup() {
    use rosetta_web::pages::{TranslationForm, TranslationRow};
    let value = "\n</textarea><script>sample</script> & tea";
    let form = TranslationForm {
        text: value.into(),
        ..Default::default()
    };
    let rows = [TranslationRow {
        original: value,
        target: "en",
        result: value.into(),
    }];
    for html in [
        PAGE.about_editor(value, false, true),
        PAGE.translation(&[], &form, Some(&rows)),
    ] {
        assert_eq!(html.matches("</textarea>").count(), 1);
        assert!(
            html.contains("\n\n&lt;/textarea&gt;&lt;script&gt;sample&lt;/script&gt; &amp; tea")
        );
        assert!(!html.contains("<script>sample") && !html.contains("rel=\"canonical\""));
        assert!(html.contains("noindex, follow"));
    }
}

#[test]
fn wallpaper_metadata_switches_with_local_image_availability() {
    use rosetta_web::pages::Wallpaper;
    let mut card = Wallpaper {
        date: "2024-02-29",
        title: "A \"quoted\" <title>",
        credit: "A & B",
        image: "/api/bing/image?src=example".into(),
        available: false,
    };
    let missing = PAGE.wallpapers(Some(std::slice::from_ref(&card)));
    assert!(missing.contains("noindex, follow") && !missing.contains("download="));
    card.available = true;
    let page = PAGE.wallpapers(Some(&[card]));
    assert!(page.contains("rel=\"canonical\" href=\"https://example.test/en/wallpapers\""));
    assert!(page.contains("href=\"/zh_Hant/wallpapers\""));
    assert!(
        page.contains("&lt;title&gt;")
            && page.contains("A &amp; B")
            && page.contains("download=\"bing-2024-02-29\"")
    );
}

#[test]
fn feeds_and_canonicals_use_only_the_configured_origin_and_normalized_page_number() {
    let index = PAGE.listing(false, &[], 1, true);
    assert!(index.contains(r#"rel="canonical" href="https://example.test/en/posts""#));
    assert!(!index.contains("?page=1"));
    assert!(index.contains(r#"rel="next" href="/en/posts?page=2""#));
    let second = PAGE.listing(false, &[], 2, false);
    assert!(second.contains(r#"rel="prev" href="/en/posts""#));
    assert!(
        second.contains(r#"hreflang="zh-Hant" href="https://example.test/zh_Hant/posts?page=2""#)
    );
    assert!(!second.contains("<script"));
}

#[test]
fn public_markup_does_not_treat_titles_as_html() {
    let result = PAGE.article(
        &Post {
            slug: "notes".into(),
            title: "A <span> & B".into(),
            body: "**text**".into(),
            published_at: "2026-01-02 03:04:05".into(),
            word_count: 1,
            series_id: None,
            series_order: 0,
            generation: 0,
            is_pinned: false,
            withdrawn: false,
            category: None,
            tags: vec![],
        },
        None,
        None,
        &Default::default(),
        &[],
        Default::default(),
    );
    assert!(!result.contains("post-navigation"));
    assert!(!result.contains("related-posts"));
    assert!(result.contains("A &lt;span&gt; &amp; B"));
    assert!(result.contains("Island &amp; Coast"));
    assert!(result.contains("<strong>text</strong>"));
    assert!(!result.contains("A <span>"));
    assert!(!result.contains("<script"));
}

#[test]
fn preserve_literal_markup_and_initial_newline_in_the_editing_surface() {
    let html = PAGE.editor(Draft {
        body: "\n</textarea> & notes",
        ..Default::default()
    });
    assert_eq!(html.matches("</textarea>").count(), 1);
    assert!(html.contains("\n\n&lt;/textarea&gt; &amp; notes</textarea>"));
}

#[test]
fn private_and_missing_pages_do_not_advertise_themselves_to_search_engines() {
    for body in [
        PAGE.account(true, "SQLite", Credentials::default()),
        PAGE.missing(),
        PAGE.dashboard(&[], 0, 1, false, 0),
        PAGE.drafts(&[], 0, 1, false),
        PAGE.trash(&[], 0, 1, false, 0),
        PAGE.trash_notice("Test"),
        PAGE.editor(Draft::default()),
        PAGE.manage_terms(Kind::Category, &[], TermForm::default()),
        PAGE.manage_terms(Kind::Tag, &[], TermForm::default()),
    ] {
        assert!(body.contains(r#"content="noindex, follow""#));
        assert!(!body.contains("canonical"));
        assert!(!body.contains("hreflang="));
    }
}

fn design() -> TermCount {
    TermCount {
        term: Term {
            slug: "design".into(),
            name: "设计".into(),
            name_en: "Design & craft".into(),
            name_ja: "デザイン".into(),
            name_zh_hant: "設計".into(),
        },
        count: 7,
    }
}

#[test]
fn topic_management_keeps_both_namespaces_and_actions_in_the_current_language() {
    let rows = [design()];
    for (lang, label) in [
        (Lang::Zh, "设计"),
        (Lang::En, "Design &amp; craft"),
        (Lang::Ja, "デザイン"),
        (Lang::Hant, "設計"),
    ] {
        let page = Page { lang, ..PAGE };
        let dashboard = page.dashboard(&[], 0, 1, false, 0);
        for kind in Kind::ALL {
            let index = lang.path(&format!("/admin{}", kind.path()));
            assert!(dashboard.contains(&format!(r#"href="{index}""#)));
            let html = page.manage_terms(kind, &rows, TermForm::default());
            assert!(html.contains(&format!(r#"action="{index}""#)));
            assert!(!html.contains("/delete"));
            assert!(html.contains(&format!(r#"href="{index}/design/edit""#)));
            let archive = lang.path(&format!("{}/design", kind.path()));
            assert!(html.contains(&format!(r#"href="{archive}">{label}</a>"#)));
            let edit = page.manage_terms(
                kind,
                &rows,
                TermForm {
                    values: Some(&rows[0].term),
                    editing: true,
                    error: None,
                },
            );
            for action in ["edit", "delete"] {
                assert!(edit.contains(&format!(r#"action="{index}/design/{action}""#)));
            }
            assert!(edit.contains("readonly"));
            assert!(edit.contains(r#"name="name_ja" value="デザイン""#));
            assert!(edit.contains(r#"name="name_zh_hant" value="設計""#));
        }
    }
}

#[test]
fn invalid_names_are_preserved_as_plain_text_in_the_create_form() {
    let invalid = Term {
        name: "A & B".into(),
        name_en: "<strong>Test</strong>".into(),
        slug: "design".into(),
        ..Default::default()
    };
    let html = PAGE.manage_terms(
        Kind::Tag,
        &[],
        TermForm {
            values: Some(&invalid),
            editing: false,
            error: Some("Fix <name>"),
        },
    );
    let (_, alert) = html.split_once(r#"role="alert""#).unwrap();
    assert_eq!(
        alert
            .split_once('>')
            .unwrap()
            .1
            .split_once("</p>")
            .unwrap()
            .0,
        "Fix &lt;name&gt;"
    );
    assert!(html.contains(r#"name="name" value="A &amp; B""#));
    assert!(html.contains(r#"name="name_en" value="&lt;strong&gt;Test&lt;/strong&gt;""#));
    assert!(!html.contains("<strong>Test</strong>"));
    assert!(!html.contains("/delete"));
}

#[test]
fn editor_marks_saved_choices_and_always_provides_the_empty_category() {
    let blank = PAGE.editor(Draft::default());
    assert!(blank.contains(r#"<select id="category" name="category""#));
    assert!(blank.contains(r#"<option value="" selected"#));
    let rows = [
        design(),
        TermCount {
            term: Term {
                slug: "travel".into(),
                name: "旅行".into(),
                ..Default::default()
            },
            count: 0,
        },
    ];
    let html = PAGE.editor(Draft {
        editing: true,
        slug: "notes",
        categories: &rows,
        tags: &rows,
        selected_category: "design",
        selected_tags: &["travel".into()],
        ..Default::default()
    });
    assert!(html.contains(r#"<option value=""#));
    assert!(html.contains(r#"<option value="design" selected"#));
    assert!(html.contains(r#"name="tags" value="travel" checked"#));
    for (id, expected) in [("category", "design"), ("series_id", "")] {
        let select = html
            .split_once(&format!(r#"<select id="{id}""#))
            .unwrap()
            .1
            .split_once("</select>")
            .unwrap()
            .0;
        assert_eq!(select.matches(" selected").count(), 1, "{id}");
        assert!(select.contains(&format!(r#"<option value="{expected}" selected"#)));
    }
    assert_eq!(html.matches(" checked").count(), 1);
    assert!(html.contains("Design &amp; craft"));
    assert!(html.contains("旅行"));
}

#[test]
fn tables_and_markdown_links_are_rendered_without_inline_styles() {
    let output = markdown("|Name|\n|---|\n|[Rosetta](/posts)|\n\n<p style=\"color:red\">Test</p>");
    assert!(output.contains("<table>"));
    assert!(output.contains("href=\"/posts\""));
    assert!(!output.contains("style="));
}
