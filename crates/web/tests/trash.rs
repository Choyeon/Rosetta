//! The management page and editor must work even with scripts disabled.

use rosetta_database::{DraftSummary, Post, TrashEntry};
use rosetta_web::{Draft, Lang, Page, ServerDraft};

const PAGE: Page<'static> = Page {
    base: "https://example.test",
    site: "Island",
    lang: Lang::En,
    show_rss: true,
};

fn entry() -> TrashEntry {
    TrashEntry {
        id: 171,
        resource_type: rosetta_database::TrashKind::Post,
        can_restore: true,
        comment_id: None,
        author_name: None,
        status: None,
        is_pinned: None,
        slug: "coast".into(),
        title: "Light & <em>sky</em>".into(),
        deleted_at: "2026-12-20 08:27:11".into(),
        expires_at: "2027-01-19 08:27:11".into(),
        published: true,
        has_draft: true,
    }
}

fn saved() -> ServerDraft<'static> {
    ServerDraft {
        version: 37,
        saved_at: Some("2026-12-20 15:00:00"),
        conflict: None,
    }
}

fn form<'a>(html: &'a str, action: &str) -> &'a str {
    let (_, start) = html.split_once(&format!(r#"action="{action}""#)).unwrap();
    start.split_once("</form>").unwrap().0
}

#[test]
fn trash_links_forms_and_pagination_keep_the_current_language() {
    for (lang, label) in [
        (Lang::Zh, "回收站"),
        (Lang::En, "Trash"),
        (Lang::Ja, "ゴミ箱"),
        (Lang::Hant, "回收站"),
    ] {
        let page = Page { lang, ..PAGE };
        let path = lang.path("/admin/trash");
        for html in [
            page.dashboard(&[], 0, 1, false, 0),
            page.drafts(&[], 0, 1, false),
        ] {
            assert!(html.contains(&format!(r#"href="{path}">{label}</a>"#)));
        }
        let html = page.trash(&[entry()], 42, 1, true, 171);
        assert!(html.contains(&format!(r#"href="{path}" aria-current="page">{label}</a>"#)));
        assert!(html.contains(&format!(r#"rel="next" href="{path}?page=2""#)));
        assert!(html.contains("Light &amp; &lt;em&gt;sky&lt;/em&gt;"));
        assert!(html.contains("2026-12-20 08:27:11"));
        assert!(html.contains("2027-01-19 08:27:11"));
        assert!(!html.contains(r#"href="/posts/coast""#));
        let purge = form(&html, &format!("{path}/171/purge"));
        assert!(purge.contains(r#"name="confirm" value="purge""#));
        let restore = form(&html, &format!("{path}/171/restore"));
        assert!(restore.contains(r#"type="submit""#));
        let empty = form(&html, &format!("{path}/empty"));
        assert!(empty.contains(r#"name="confirm" value="empty""#));
        assert!(empty.contains(r#"name="through_id" value="171""#));
        let second = page.trash(&[entry()], 42, 2, true, 179);
        assert!(second.contains(&format!(r#"rel="prev" href="{path}""#)));
        assert!(!second.contains("/trash/empty"));
        for other in Lang::ALL {
            let switch = other.path("/admin/trash?page=2");
            assert!(second.contains(&format!(r#"href="{switch}""#)));
        }
    }
}

#[test]
fn empty_trash_has_no_destructive_controls_and_errors_link_back() {
    let empty = PAGE.trash(&[], 0, 1, false, 0);
    assert!(empty.contains("Trash is empty."));
    assert!(!empty.contains("/trash/empty"));
    assert!(!empty.contains(r#"class="danger""#));
    let message = PAGE.trash_notice("Conflict with <title>");
    assert!(message.contains(r#"role="alert">Conflict with &lt;title&gt;"#));
    for path in ["/en/admin/trash", "/en/admin/drafts", "/en/admin"] {
        assert!(message.contains(&format!(r#"href="{path}""#)));
    }
}

#[test]
fn restore_confirmation_distinguishes_published_and_private_content() {
    let mut row = entry();
    let path = "/en/admin/trash/171/restore";
    let html = PAGE.trash(std::slice::from_ref(&row), 1, 1, false, 171);
    assert!(form(&html, path).contains("Pending edits will stay in Drafts"));
    row.has_draft = false;
    let live = PAGE.trash(std::slice::from_ref(&row), 1, 1, false, 171);
    assert!(form(&live, path).contains("go live immediately"));
    row.published = false;
    row.has_draft = true;
    row.title.clear();
    let private = PAGE.trash(&[row], 1, 1, false, 171);
    assert!(form(&private, path).contains("stays private"));
    assert!(!private.contains("go live"));
    assert!(private.contains("Untitled"));
}

#[test]
fn live_editor_and_pending_edits_submit_the_precise_versions_being_removed() {
    for lang in Lang::ALL {
        let page = Page { lang, ..PAGE };
        let path = lang.path("/admin/posts/coast");
        for server in [None, Some(saved())] {
            let html = page.editor(Draft {
                editing: true,
                server,
                slug: "coast",
                version: "live",
                ..Default::default()
            });
            for action in ["delete", "withdraw"] {
                let fields = form(&html, &format!("{path}/{action}"));
                assert!(fields.contains(r#"name="version" value="live""#));
                assert_eq!(
                    fields.contains(r#"name="draft_version" value="37""#),
                    server.is_some()
                );
            }
        }
    }
}

#[test]
fn a_new_server_draft_can_be_trashed_or_discarded_but_never_withdrawn() {
    let blank = PAGE.editor(Draft::default());
    assert!(!blank.contains("/delete"));
    assert!(!blank.contains("/withdraw"));
    let html = PAGE.editor(Draft {
        slug: "coast",
        server: Some(saved()),
        ..Default::default()
    });
    let fields = form(&html, "/en/admin/posts/coast/delete");
    assert!(fields.contains(r#"name="version" value="""#));
    assert!(fields.contains(r#"name="draft_version" value="37""#));
    assert!(html.contains("/en/admin/drafts/coast/discard"));
    assert!(html.contains("Choose “Move to trash” to keep it for 30 days."));
    assert!(!html.contains("The post stays online."));
    assert!(!html.contains("/withdraw"));
}

#[test]
fn a_withdrawn_post_is_private_until_republished_and_cannot_be_discarded() {
    let draft = DraftSummary {
        slug: "coast".into(),
        title: "Coast".into(),
        version: 37,
        base_version: Some("base".into()),
        saved_at: "2026-12-20 15:00:00".into(),
        scheduled_at: None,
        withdrawn: true,
        generation: 0,
    };
    let listing = PAGE.drafts(&[draft], 1, 1, false);
    assert!(listing.contains("Unpublished post"));
    assert!(!listing.contains("Pending edits"));
    let html = PAGE.editor(Draft {
        slug: "coast",
        editing: true,
        withdrawn: true,
        version: "base",
        server: Some(saved()),
        ..Default::default()
    });
    assert!(html.contains("This post is private"));
    assert!(html.contains(">Republish</button>"));
    assert!(html.contains("/en/admin/posts/coast/delete"));
    for action in ["/discard", "/revisions", "/withdraw"] {
        assert!(!html.contains(action));
    }
}

#[test]
fn conflicted_and_rejected_forms_do_not_offer_withdrawal_or_trash_actions() {
    let post = Post {
        slug: "coast".into(),
        title: "Coast".into(),
        body: "A new version".into(),
        published_at: "2026-12-20 08:27:11".into(),
        word_count: 3,
        series_id: None,
        series_order: 0,
        generation: 3,
        is_pinned: false,
        withdrawn: true,
        category: None,
        tags: vec![],
    };
    let review = PAGE.editor(Draft {
        slug: "coast",
        editing: true,
        withdrawn: true,
        server: Some(ServerDraft {
            conflict: Some((&post, "new")),
            ..saved()
        }),
        ..Default::default()
    });
    assert!(review.contains("Last published version"));
    assert!(review.contains("I reviewed the last published version"));
    assert!(!review.contains("Published now"));
    let rejected = PAGE.editor(Draft {
        slug: "coast",
        editing: true,
        error: Some("Failed"),
        ..Default::default()
    });
    for html in [review, rejected] {
        assert!(!html.contains("/withdraw"));
        assert!(!html.contains("/delete"));
    }
}
