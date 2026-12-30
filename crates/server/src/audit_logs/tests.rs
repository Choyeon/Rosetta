use super::*;
use time::macros::datetime;

#[test]
fn retention_is_strict_and_records_even_an_empty_cleanup() {
    let now = datetime!(2026-12-01 12:00 UTC);
    let cutoff = now - Span::days(7);
    let mut store = Store::default();
    for delta in [-1, 0, 1] {
        store.append(4, Event::Upgrade, cutoff + Span::nanoseconds(delta));
    }
    let clean = store.prune(4, 7, now);
    assert_eq!(clean.deleted_count, 1);
    assert_eq!(clean.before, iso(cutoff));
    assert_eq!(store.rows[0].at, cutoff);
    assert_eq!(store.rows[2].detail["deleted_count"], 1);
    assert_eq!(store.prune(4, 7, now).deleted_count, 0);
    assert_eq!(store.rows.len(), 4);
    assert_eq!(store.rows[3].detail["deleted_count"], 0);
}

#[test]
fn date_range_failure_and_keyword_filters_use_the_same_rows() {
    let mut store = Store::default();
    for at in [
        datetime!(2026-03-02 0:00 UTC),
        datetime!(2026-03-02 23:59:59.999999 UTC),
        datetime!(2026-03-03 00:00 UTC),
    ] {
        store.append(7, Event::Upgrade, at);
    }
    let r = &mut store.rows[1];
    r.status = "failed";
    r.error_code = Some("DEMO_FAILED");
    r.ip_address = Some("127.0.0.1".into());
    let mut input = Input {
        from: "2026-03-02T01:00:00+01:00".into(),
        to: "2026-03-02".into(),
        ..Default::default()
    };
    let f = Filter::parse(input).unwrap();
    assert_eq!(store.select(&f, 0, 10).0, 2);
    input = f.input;
    input.status = Some("failed".into());
    for keyword in ["demo_failed", "127.0", "SIMULATION"] {
        input.q = keyword.into();
        let f = Filter::parse(input).unwrap();
        let (total, rows) = store.select(&f, 0, 10);
        assert_eq!(total, 1);
        assert_eq!(rows[0].id, 2);
        input = f.input;
    }
    assert_eq!(
        date("2026-03-02T12:15:01", true),
        Some(datetime!(2026-03-02 12:15:01 UTC))
    );
    assert_eq!(date("not-a-date", false), None);
}

#[test]
fn newest_thousand_follow_filtering_and_are_safe_in_spreadsheets() {
    let mut store = Store::default();
    let now = datetime!(2026-05-01 00:00 UTC);
    for _ in 0..1001 {
        store.append(1, Event::Upgrade, now);
    }
    store.append(2, Event::Flush(1), now);
    let f = Filter::parse(Input {
        user_id: "1".into(),
        ..Default::default()
    })
    .unwrap();
    let (total, mut rows) = store.select(&f, 0, EXPORT_LIMIT);
    assert_eq!(
        (total, rows.len(), rows[0].id, rows[999].id),
        (1001, 1000, 1001, 2)
    );
    assert_eq!(csv(&rows).lines().count(), 1001);
    assert_eq!(
        serde_json::to_value(&rows)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1000
    );
    rows[0].detail = json!("=sum(1,2)\"\r\nnext");
    rows[0].user.as_mut().unwrap().username = "@sample".into();
    let text = csv(&rows[..1]);
    assert!(text.contains(",\t@sample,"));
    assert!(text.contains("\"\t=sum(1,2)\"\"\r\nnext\""));
    for prefix in ["=", "+", "-", "@", "  ="] {
        assert!(csv_cell(prefix).starts_with('\t'));
    }
    assert_eq!(store.rows.len(), 1002);
}
