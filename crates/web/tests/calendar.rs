//! Verify the archive links that browsers and crawlers see before any scripts run.

use rosetta_database::{
    Post,
    calendar::{MonthCount, YearCount},
};
use rosetta_web::{Lang, Page};

const PAGE: Page<'static> = Page {
    base: "https://example.test",
    site: "Island & Coast",
    lang: Lang::En,
    show_rss: true,
};

fn year() -> YearCount {
    YearCount {
        year: 2024,
        count: 32,
        months: vec![
            MonthCount {
                month: 12,
                count: 7,
            },
            MonthCount {
                month: 2,
                count: 25,
            },
        ],
    }
}

fn post() -> Post {
    Post {
        slug: "shore".into(),
        title: "Sea & sky".into(),
        body: "At low tide".into(),
        published_at: "2024-02-29 12:00:00".into(),
        word_count: 3,
        series_id: None,
        series_order: 0,
        generation: 0,
        is_pinned: false,
        withdrawn: false,
        category: None,
        tags: vec![],
    }
}

#[test]
fn archive_index_lists_each_period_once_and_includes_post_excerpts() {
    let html = PAGE.calendar_index(&[year()], &[post()], 1, true);
    for path in [
        "/en/archive/2024",
        "/en/archive/2024/12",
        "/en/archive/2024/02",
    ] {
        assert_eq!(
            html.matches(&format!(r#"href="{path}""#)).count(),
            1,
            "{path}"
        );
    }
    for count in [32, 7, 25] {
        assert!(html.contains(&format!("<small>{count}</small>")));
    }
    assert!(html.contains(r#"href="/en/posts/shore">Sea &amp; sky</a>"#));
    assert!(html.contains("At low tide"));
    assert!(html.contains(r#"rel="next" href="/en/archive?page=2""#));
}

#[test]
fn archive_empty_state_is_localized_without_a_second_empty_message() {
    let html = PAGE.calendar_index(&[], &[], 1, false);
    assert!(html.contains("Nothing to archive yet."));
    assert!(!html.contains("No posts yet."));
    assert!(!html.contains("calendar-links"));
}

#[test]
fn links_for_the_same_month_in_different_years_have_distinct_accessible_names() {
    let previous = YearCount {
        year: 2023,
        count: 1,
        months: vec![MonthCount { month: 2, count: 1 }],
    };
    let html = PAGE.calendar_index(&[year(), previous], &[post()], 1, false);
    assert!(html.contains(r#"href="/en/archive/2024/02" aria-label="February 2024, 25 posts""#));
    assert!(html.contains(r#"href="/en/archive/2023/02" aria-label="February 2023, 1 post""#));
}

#[test]
fn month_pages_keep_localized_sibling_links_and_page_number_across_languages() {
    for (lang, prefix, month) in [
        (Lang::Zh, "", "2024年2月"),
        (Lang::En, "/en", "February 2024"),
        (Lang::Ja, "/ja", "2024年2月"),
        (Lang::Hant, "/zh_Hant", "2024年2月"),
    ] {
        let html = Page { lang, ..PAGE }.calendar_period(&year(), Some(2), &[post()], 2, false);
        let path = format!("{prefix}/archive/2024/02");
        assert!(html.contains(&format!("<h1>{month}</h1>")));
        assert!(html.contains(&format!(
            r#"rel="canonical" href="https://example.test{path}?page=2""#
        )));
        assert!(html.contains(&format!(r#"rel="prev" href="{path}""#)));
        assert!(html.contains(&format!(r#"href="{prefix}/archive/2024/12""#)));
        assert!(html.contains(&format!(r#"href="{prefix}/posts/shore""#)));
        assert!(html.contains(&format!(r#"href="{path}" aria-current="page""#)));
        assert!(html.contains(
            r#"hreflang="zh-Hant" href="https://example.test/zh_Hant/archive/2024/02?page=2""#
        ));
        assert!(html.contains(r#"<a lang="ja" href="/ja/archive/2024/02?page=2""#));
        assert!(!html.contains("rel=\"next\""));
    }
}

#[test]
fn year_pages_use_four_digit_years_and_pad_months_in_links() {
    let row = YearCount {
        year: 987,
        ..year()
    };
    let html = PAGE.calendar_period(&row, None, &[post()], 1, true);
    assert!(html.contains(r#"href="/en/archive/0987" aria-current="page""#));
    assert!(html.contains(r#"href="/en/archive/0987/02""#));
    assert!(html.contains(r#"rel="next" href="/en/archive/0987?page=2""#));
}
