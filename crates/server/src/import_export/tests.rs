use super::*;
use archive::Archive;

fn bundle(entries: &[(&str, Value)]) -> Vec<u8> {
    let mut file = Archive::default();
    for (key, data) in entries {
        file.add(key, &serde_json::to_vec(data).unwrap()).unwrap();
    }
    file.finish()
}
#[test]
fn headers_integrity_paths_duplicates_and_expansion_limit() {
    let bytes = bundle(&[("posts.json", json!([]))]);
    let central = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let check = |data: &[u8]| archive::read(data, &["posts.json", "tags.json"]);
    assert_eq!(check(&bytes).unwrap()["posts.json"], b"[]");
    for len in 0..bytes.len() {
        assert!(check(&bytes[..len]).is_err());
    }
    for index in [6, 8, 14, 30, 40, central + 42] {
        let mut damaged = bytes.clone();
        damaged[index] ^= 1;
        assert!(check(&damaged).is_err());
    }
    let mut oversized = bytes.clone();
    for start in [22, central + 24] {
        oversized[start..start + 4].copy_from_slice(&(MAX_BYTES as u32 + 1).to_le_bytes());
    }
    assert!(matches!(check(&oversized), Err(Error::Size)));
    let mut traversal = bytes.clone();
    for start in [30, central + 46] {
        traversal[start..start + 10].copy_from_slice(b"../a1.json");
    }
    assert!(check(&traversal).is_err());
    for name in ["../x.json", "C:fake", "foo/bar", "\\item", ".file", "a..md"] {
        assert!(Archive::default().add(name, b"").is_err());
    }
    assert!(
        check(&bundle(&[
            ("posts.json", json!([])),
            ("posts.json", json!([]))
        ]))
        .is_err()
    );
    assert!(check(&bundle(&[("other.json", json!([]))])).is_err());
}

#[test]
fn arrays_slugs_associations_protection_and_metadata() {
    let post =
        json!({"slug":"topic","title":{"zh":"Title"},"content":{"zh":"Body"},"status":"published"});
    for invalid in [
        json!(null),
        json!({}),
        json!([42]),
        json!([{"title":"missing slug"}]),
        json!([{"slug":"metadata","title":"no body"}]),
        json!([post, post]),
    ] {
        assert!(import::parse(&bundle(&[("posts.json", invalid)]), Action::Posts).is_err());
    }
    for (field, value) in [
        ("tags", json!([3])),
        ("category", json!("bad")),
        ("slug", json!("../x")),
        ("visibility", json!("private")),
        ("has_password", json!(true)),
        ("status", json!("hidden")),
        ("created_at", json!("invalid")),
    ] {
        let mut record = post.clone();
        record[field] = value;
        assert!(
            import::parse(&bundle(&[("posts.json", json!([record]))]), Action::Posts).is_err(),
            "{field}"
        );
    }
    assert!(
        import::parse(
            &bundle(&[("tags.json", json!([{"name":"no slug"}]))]),
            Action::Posts
        )
        .is_err()
    );
    assert!(
        import::parse(&bundle(&[]), Action::Posts)
            .unwrap()
            .unwrap()
            .0
            .posts
            .is_empty()
    );
}
#[test]
fn legacy_backup_counts_must_match_and_unsupported_versions_fail() {
    let mut files = Vec::new();
    let mut counts = json!({});
    for key in [
        "posts",
        "categories",
        "tags",
        "users",
        "site_config",
        "media",
        "announcements",
        "hero_slides",
        "friend_links",
        "navigations",
        "comments",
        "pages",
    ] {
        counts[key] = json!(0);
        files.push((format!("{key}.json"), json!([])));
    }
    for (version, n, valid) in [("1.0", 0, true), ("1.0", 1, false), ("other", 0, false)] {
        counts["posts"] = json!(n);
        let mut entries = files
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect::<Vec<_>>();
        entries.push(("manifest.json", json!({"version":version,"counts":counts})));
        assert_eq!(
            import::parse(&bundle(&entries), Action::Restore).is_ok(),
            valid
        );
    }
}

#[test]
fn refuses_too_many_rows_before_building_an_unbounded_vector() {
    let labels = vec![json!({"slug":"one","name":"One"}); db::MAX_ROWS + 1];
    let data = bundle(&[("tags.json", json!(labels))]);
    assert!(matches!(
        import::parse(&data, Action::Posts),
        Err(Error::Size)
    ));
}
