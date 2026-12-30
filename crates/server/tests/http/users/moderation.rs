use super::history::call;
use super::*;
use rosetta_database::Review;

const LEGACY: &str = "/api/admin/comments";
const QUEUE: &str = "/api/v1/admin/comments";
const PAGE: &str = "/admin/interaction/comments";
const MINE: &str = "/api/v1/users/me/comments";
const PUBLIC: &str = "/api/posts/1/comments";

async fn setup() -> anyhow::Result<(Database, Client, Client, Client)> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_router(
        rosetta::app_with_review(db.clone(), ORIGIN, Review::Required).await?,
    )
    .await;
    let (staff, _) = add(&owner, "moderator", "admin").await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("hot", "Test <em>", "PrivateBodyMarker").await?;
    reader
        .post(PUBLIC, &json!({"content":"First <em> & 10%_!"}), S::CREATED)
        .await;
    Ok((db, owner, staff, reader))
}

async fn change(c: &Client, path: &str, data: Value, expected: S) -> Value {
    value(
        c.request(Method::PATCH, path, Some(ORIGIN), Some(&data), expected)
            .await,
    )
}

#[tokio::test]
async fn staff_only_before_filters_and_single_decisions() -> anyhow::Result<()> {
    let (_db, owner, staff, reader) = setup().await?;
    let (editor, _) = add(&owner, "editor", "editor").await;
    for prefix in [LEGACY, QUEUE] {
        let target = format!("{prefix}/1");
        for (actor, expected) in [
            (&reader, S::FORBIDDEN),
            (&editor, S::FORBIDDEN),
            (&owner.visitor(), S::UNAUTHORIZED),
        ] {
            call(actor, Method::GET, &format!("{prefix}?page=0"), expected).await;
            change(actor, &target, json!({"active":true}), expected).await;
            for action in ["approve", "reject", "spam"] {
                call(actor, Method::POST, &format!("{target}/{action}"), expected).await;
            }
        }
        staff
            .request(
                Method::PATCH,
                &target,
                None,
                Some(&json!({"active":true})),
                S::FORBIDDEN,
            )
            .await;
        staff
            .request(
                Method::POST,
                &format!("{target}/approve"),
                None,
                None,
                S::FORBIDDEN,
            )
            .await;
        for q in [
            "status=other",
            "page=0",
            "page_size=101",
            "reported_only=invalid",
            "keyword=%00",
            "keyword=x&keyword=y",
        ] {
            call(
                &staff,
                Method::GET,
                &format!("{prefix}?{q}"),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        }
        for patch in [
            json!({}),
            json!({"version":1}),
            json!({"status":"deleted"}),
            json!({"active":"true"}),
            json!({"content":"  "}),
            json!({"content":"字".repeat(3001)}),
            json!({"status":"spam","user_id":1}),
            json!({"version":0,"active":true}),
            json!({"version":null,"active":true}),
            json!(["approved", null, null, null, 1]),
        ] {
            let error = change(&staff, &target, patch, S::UNPROCESSABLE_ENTITY).await;
            assert_eq!(
                error["error_code"],
                if prefix == LEGACY {
                    "VALIDATION_ERROR"
                } else {
                    "VALIDATION_FAILED"
                }
            );
        }
        let bad = call(
            &owner,
            Method::POST,
            &format!("{prefix}/999/spam"),
            S::NOT_FOUND,
        )
        .await;
        assert_eq!(bad["error_code"], "COMMENT_NOT_FOUND");
        change(
            &staff,
            &format!("{prefix}/abc"),
            json!({"active":true}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        staff
            .post(
                &format!("{target}/approve"),
                &json!({"content":"unexpected"}),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
    }
    assert_eq!(staff.data(QUEUE).await["items"][0]["version"], 1);
    Ok(())
}

#[tokio::test]
async fn queue_filters_before_pagination_and_exposes_only_display_fields() -> anyhow::Result<()> {
    let (db, owner, staff, reader) = setup().await?;
    owner
        .post(PUBLIC, &json!({"content":"second"}), S::CREATED)
        .await;
    let search = "?status=pending&keyword=FIRST&page_size=1";
    let list = call(&staff, Method::GET, &format!("{LEGACY}{search}"), S::OK).await;
    assert_eq!(list, owner.data(&format!("{QUEUE}{search}")).await);
    assert_eq!(list["total"], 1);
    let row = &list["items"][0];
    assert_eq!(row["user_ref"]["username"], "reader");
    assert_eq!(row["post_ref"]["slug"], "hot");
    assert_eq!(row["active"], false);
    for omitted in [
        "email",
        "password",
        "session_version",
        "PrivateBodyMarker",
        "author_ip",
    ] {
        assert!(!row.to_string().contains(omitted));
    }
    assert_eq!(
        staff.data(&format!("{QUEUE}?keyword=%25_!")).await["items"],
        list["items"]
    );
    assert_eq!(
        staff.data(&format!("{QUEUE}?keyword=reader")).await["total"],
        1
    );
    let page = staff
        .data(&format!("{QUEUE}?status=all&page_size=1&page=2"))
        .await;
    assert_eq!(page["items"][0], *row);
    assert_eq!(page["total_pages"], 2);
    let past = staff.data(&format!("{QUEUE}?page=3&page_size=1")).await;
    assert_eq!(
        past,
        json!({"items":[],"total":2,"total_pages":2,"page":3,"page_size":1})
    );
    db.withdraw("hot", "base", None).await?;
    assert_eq!(
        staff.data(QUEUE).await["items"][0]["post_ref"]["visible"],
        false
    );
    assert!(!staff.get(PAGE, S::OK).await.contains("/posts/slug/hot"));
    assert!(reader.data(MINE).await["items"][0]["post_slug"].is_null());
    Ok(())
}

#[tokio::test]
async fn decisions_change_public_and_private_reads_without_changing_totals() -> anyhow::Result<()> {
    let (db, owner, staff, reader) = setup().await?;
    let guest = owner.visitor();
    for (i, (action, state)) in [
        ("approve", "approved"),
        ("reject", "rejected"),
        ("spam", "spam"),
    ]
    .into_iter()
    .enumerate()
    {
        let prefix = if i == 1 { QUEUE } else { LEGACY };
        let result = call(&staff, Method::POST, &format!("{prefix}/1/{action}"), S::OK).await;
        let row = if i == 1 { &result["data"] } else { &result };
        assert_eq!(row["status"], state);
        assert_eq!(row["version"], i + 2);
        let active = state == "approved";
        assert_eq!(reader.data(MINE).await["items"][0]["active"], active);
        assert_eq!(reader.data("/api/v1/users/me/stats").await["comments"], 1);
        assert_eq!(
            guest.get("/comments/hot", S::OK).await.contains("First"),
            active
        );
        assert_eq!(
            call(
                &owner,
                Method::GET,
                &format!("{PUBLIC}?include_unapproved=true"),
                S::OK
            )
            .await["total"],
            1
        );
        assert_eq!(
            staff.data(&format!("{QUEUE}?status={state}")).await["total"],
            1
        );
    }
    let path = format!("{LEGACY}/1");
    let off = change(&staff, &path, json!({"active":false}), S::OK).await;
    assert_eq!(off["status"], "spam");
    assert_eq!(off["version"], 4);
    let waiting=change(&staff,&path,json!({"status":"pending","active":true,"is_pinned":true,"content":"  New <em>  ","version":4}),S::OK).await;
    assert_eq!(waiting["active"], false);
    assert_eq!(waiting["content"], "New <em>");
    assert_eq!(
        change(
            &owner,
            &path,
            json!({"version":4,"active":true}),
            S::CONFLICT
        )
        .await["error_code"],
        "COMMENT_CHANGED"
    );
    assert!(!guest.get("/comments/hot", S::OK).await.contains("New"));
    let visible = change(
        &staff,
        &format!("{QUEUE}/1"),
        json!({"active":true,"version":5}),
        S::OK,
    )
    .await;
    assert_eq!(visible["data"]["status"], "approved");
    let public = call(&guest, Method::GET, PUBLIC, S::OK).await;
    assert_eq!(public["items"][0]["is_pinned"], true);
    assert!(public["items"][0].get("user_ref").is_none());
    let bin = db.trash_post("hot", None).await?.unwrap();
    assert_eq!(staff.data(QUEUE).await["total"], 0);
    change(&owner, &path, json!({"active":false}), S::NOT_FOUND).await;
    db.restore_trash(bin).await?;
    change(
        &owner,
        &path,
        json!({"active":false,"version":6}),
        S::CONFLICT,
    )
    .await;
    let inactive = change(&owner, &path, json!({"active":false}), S::OK).await;
    assert_eq!(inactive["status"], "rejected");
    Ok(())
}

#[tokio::test]
async fn localized_forms_keep_filters_and_refuse_another_reviewers_stale_submission()
-> anyhow::Result<()> {
    let (_db, owner, staff, reader) = setup().await?;
    let path = format!("{PAGE}?status=pending&keyword=10%25");
    for lang in ["", "/en", "/ja", "/zh_Hant"] {
        let route = format!("{lang}{path}");
        for (user, to) in [(&owner.visitor(), "/login"), (&reader, "/account")] {
            let reply = user
                .request(Method::GET, &route, None, None, S::SEE_OTHER)
                .await;
            assert_eq!(reply.headers[header::LOCATION], format!("{lang}{to}"));
        }
        let html = staff.get(&route, S::OK).await;
        assert!(html.contains("noindex, follow") && html.contains("/posts/slug/hot"));
        assert!(html.contains("First &lt;em&gt;") && !html.contains("<em>"));
        assert!(html.contains("status=pending&amp;keyword=10%25"));
        staff
            .get(&format!("{lang}{PAGE}?page=0"), S::NOT_FOUND)
            .await;
    }
    let form = [
        ("id", "1"),
        ("action", "approved"),
        ("version", "1"),
        ("reviewer", "2"),
    ];
    owner.submit(&path, &form, S::CONFLICT).await;
    let reply = staff.submit(&path, &form, S::SEE_OTHER).await;
    assert_eq!(reply.headers[header::LOCATION], path);
    let stale = staff.submit(&path, &form, S::CONFLICT).await;
    assert!(
        stale
            .body
            .contains(r#"href="/admin/interaction/comments?status=pending&amp;keyword=10%25""#)
    );
    assert!(stale.body.contains(r#"role="alert""#));
    assert!(!staff.get(&path, S::OK).await.contains("First"));
    assert_eq!(reader.data(MINE).await["items"][0]["active"], true);
    Ok(())
}

const TRASH: &str = "/api/v1/trash";

async fn delete_json(c: &Client, path: &str, body: Value, status: S) -> Value {
    value(
        c.request(Method::DELETE, path, Some(ORIGIN), Some(&body), status)
            .await,
    )
}

#[tokio::test]
async fn removal_and_batch_require_staff_origin_and_well_formed_inputs() -> anyhow::Result<()> {
    let (_db, owner, staff, reader) = setup().await?;
    let (editor, _) = add(&owner, "editing", "editor").await;
    for prefix in [LEGACY, QUEUE] {
        let batch = format!("{prefix}/batch");
        let target = format!("{prefix}/1");
        for (method, path) in [(Method::DELETE, &target), (Method::POST, &batch)] {
            for (actor, expected) in [
                (&owner.visitor(), S::UNAUTHORIZED),
                (&reader, S::FORBIDDEN),
                (&editor, S::FORBIDDEN),
            ] {
                call(actor, method.clone(), path, expected).await;
            }
            staff.request(method, path, None, None, S::FORBIDDEN).await;
        }
        for data in [
            json!({"ids":[],"action":"delete"}),
            json!({"ids":vec![1;101],"action":"approve"}),
            json!({"ids":[0],"action":"approve"}),
            json!({"ids":[1],"action":"pin"}),
            json!({"ids":[1],"action":"approve","versions":[]}),
            json!({"ids":[1],"action":"approve","versions":null}),
            json!({"ids":[1],"action":"approve","extra":true}),
            json!([[1], "delete"]),
        ] {
            staff.post(&batch, &data, S::UNPROCESSABLE_ENTITY).await;
        }
        for data in [
            json!({"version":null}),
            json!({"version":0}),
            json!({"active":false}),
            json!([]),
        ] {
            delete_json(&staff, &target, data, S::UNPROCESSABLE_ENTITY).await;
        }
        call(
            &staff,
            Method::DELETE,
            &format!("{target}?version=1"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        call(
            &owner,
            Method::DELETE,
            &format!("{prefix}/999"),
            S::NOT_FOUND,
        )
        .await;
    }
    assert_eq!(owner.data(TRASH).await["total"], 0);
    assert_eq!(staff.data(QUEUE).await["items"][0]["version"], 1);
    Ok(())
}

#[tokio::test]
async fn both_batch_routes_handle_all_actions_and_count_unique_matches() -> anyhow::Result<()> {
    let (_db, owner, staff, reader) = setup().await?;
    owner
        .post(PUBLIC, &json!({"content":"Second"}), S::CREATED)
        .await;
    for prefix in [LEGACY, QUEUE] {
        for (action, status) in [
            ("approve", "approved"),
            ("reject", "rejected"),
            ("spam", "spam"),
            ("delete", ""),
        ] {
            let body = json!({"ids":[1,2,1,999],"action":action});
            let result = value(staff.post(&format!("{prefix}/batch"), &body, S::OK).await);
            if prefix == LEGACY {
                assert_eq!(result, json!({"success":true,"message":"已处理 2 条"}));
            } else {
                assert_eq!(result["data"]["processed"], 2);
                assert_eq!(result["data"]["changed"], 2);
            }
            let visible = if action == "approve" { 2 } else { 0 };
            assert_eq!(
                call(&reader, Method::GET, PUBLIC, S::OK).await["total"],
                visible
            );
            if action == "delete" {
                assert_eq!(staff.data(QUEUE).await["total"], 0);
                assert_eq!(reader.data(MINE).await["total"], 0);
                assert_eq!(reader.data("/api/v1/users/me/stats").await["comments"], 0);
                let list = staff.data(&format!("{TRASH}?resource_type=comment")).await;
                assert_eq!(list["total"], 2);
                for entry in list["items"].as_array().unwrap() {
                    let restore = format!("{TRASH}/{}/restore", entry["id"]);
                    reader.post(&restore, &json!({}), S::FORBIDDEN).await;
                    let row = value(staff.post(&restore, &json!({}), S::OK).await);
                    assert_eq!(row["data"]["comment_id"], entry["comment_id"]);
                    staff.post(&restore, &json!({}), S::NOT_FOUND).await;
                }
            } else {
                assert_eq!(
                    owner.data(&format!("{QUEUE}?status={status}")).await["total"],
                    2
                );
            }
        }
    }
    assert_eq!(reader.data(MINE).await["total"], 1);
    assert_eq!(
        staff.data(&format!("{QUEUE}?status=spam")).await["total"],
        2
    );
    Ok(())
}

#[tokio::test]
async fn comment_trash_respects_article_scope_and_filtered_clear() -> anyhow::Result<()> {
    let (db, owner, staff, reader) = setup().await?;
    let path = format!("{QUEUE}/1");
    delete_json(&staff, &path, json!({"version":2}), S::CONFLICT).await;
    let bin = delete_json(&staff, &path, json!({"version":1}), S::OK).await;
    let id = &bin["data"]["trash_id"];
    let parent = db.trash_post("hot", None).await?.unwrap();
    db.publish("hot", "Different", "Replacement").await?;
    assert_eq!(owner.data(TRASH).await["total"], 2);
    let scoped = staff.data(TRASH).await;
    assert_eq!(scoped["total"], 1);
    assert_eq!(scoped["items"][0]["can_restore"], false);
    assert!(!scoped.to_string().contains("PrivateBodyMarker"));
    let restore = format!("{TRASH}/{id}/restore");
    let blocked = value(staff.post(&restore, &json!({}), S::BAD_REQUEST).await);
    assert_eq!(blocked["error_code"], "ORIGINAL_POST_MISSING");
    assert_eq!(reader.data(MINE).await["total"], 0);
    staff
        .post(
            &format!("{TRASH}/{parent}/restore"),
            &json!({}),
            S::NOT_FOUND,
        )
        .await;
    let clear = json!({"through_id":parent,"confirm":"empty"});
    delete_json(
        &owner,
        &format!("{TRASH}?resource_type=other"),
        clear.clone(),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    let result = delete_json(&owner, &format!("{TRASH}?resource_type=post"), clear, S::OK).await;
    assert_eq!(result["data"]["deleted"], 1);
    assert_eq!(owner.data(TRASH).await["total"], 1);
    owner.post(&restore, &json!({}), S::BAD_REQUEST).await;
    delete_json(
        &owner,
        &format!("{TRASH}/{id}"),
        json!({"confirm":"purge"}),
        S::OK,
    )
    .await;
    assert_eq!(owner.data(TRASH).await["total"], 0);
    Ok(())
}

#[tokio::test]
async fn native_checkboxes_preserve_filters_versions_and_actor() -> anyhow::Result<()> {
    let (_db, owner, staff, _reader) = setup().await?;
    owner
        .post(PUBLIC, &json!({"content":"Second"}), S::CREATED)
        .await;
    let batch = format!("/en{PAGE}/batch?status=pending");
    let form = [
        ("reviewer", "2"),
        ("action", "delete"),
        ("selected", "1:1"),
        ("selected", "2:1"),
    ];
    owner.submit(&batch, &form, S::CONFLICT).await;
    staff
        .submit(&batch, &form[..2], S::UNPROCESSABLE_ENTITY)
        .await;
    let mut stale = form;
    stale[3] = ("selected", "2:2");
    staff.submit(&batch, &stale, S::CONFLICT).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let html = staff
            .get(&format!("{prefix}{PAGE}?status=pending"), S::OK)
            .await;
        assert!(html.contains(&format!("{prefix}{PAGE}/batch?status=pending")));
        assert_eq!(html.matches("name=\"selected\"").count(), 2);
    }
    let redirect = staff.submit(&batch, &form, S::SEE_OTHER).await;
    assert_eq!(
        redirect.headers[header::LOCATION],
        format!("/en{PAGE}?status=pending")
    );
    let list = staff.data(TRASH).await;
    let id = &list["items"][1]["id"];
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let html = staff
            .get(
                &format!("{prefix}/admin/trash?resource_type=comment"),
                S::OK,
            )
            .await;
        assert!(html.contains("First &lt;em&gt;") && !html.contains("<em>"));
        assert!(html.contains("name=\"resource_type\" value=\"comment\""));
    }
    let restored = staff
        .submit(&format!("/ja/admin/trash/{id}/restore"), &[], S::SEE_OTHER)
        .await;
    assert_eq!(restored.headers[header::LOCATION], format!("/ja{PAGE}"));
    let single = [
        ("reviewer", "2"),
        ("id", "1"),
        ("version", "1"),
        ("action", "delete"),
    ];
    staff.submit(PAGE, &single, S::CONFLICT).await;
    let mut fresh = single;
    fresh[2] = ("version", "2");
    staff.submit(PAGE, &fresh, S::SEE_OTHER).await;
    let latest = &owner.data(TRASH).await["items"][0]["id"];
    staff
        .post(&format!("{TRASH}/{latest}/restore"), &json!({}), S::OK)
        .await;
    let legacy = call(&owner, Method::DELETE, &format!("{LEGACY}/1"), S::OK).await;
    assert_eq!(legacy["message"], "评论已移入回收站");
    Ok(())
}
