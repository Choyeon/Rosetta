use super::announcements::parse;
use super::*;
use StatusCode as S;

const API: &str = "/api/voting/polls";
const PAGE: &str = "/admin/interaction/polls";
fn input() -> Value {
    json!({"title":"Choose","choices":["One","Two"],"show_results":false,"allow_multiple":true})
}

#[tokio::test]
async fn voting_hides_counts_checks_choices_and_serializes_duplicates() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    let (reader, _) = users::add(&owner, "voter", "subscriber").await;
    let (admin, _) = users::add(&owner, "polladmin", "admin").await;
    let poll = parse(&admin.post(API, &input(), S::CREATED).await.body);
    let path = format!("{API}/{}", poll["id"]);
    let vote = format!("{path}/vote");
    let a = &poll["choices"][0]["id"];
    let b = &poll["choices"][1]["id"];
    let other = parse(
        &owner
            .post(
                API,
                &json!({"title":"Single","choices":["A","B"]}),
                S::CREATED,
            )
            .await
            .body,
    );
    let foreign = &other["choices"][0]["id"];
    let single = format!("{API}/{}/vote", other["id"]);
    let body = json!({"choice_ids":[a,b]});
    assert!(
        parse(&reader.post(&single, &body, S::BAD_REQUEST).await.body)["message"]
            .as_str()
            .unwrap()
            .contains("只能选择一个")
    );
    for ids in [json!([a, a]), json!([a, foreign]), json!([b, -1])] {
        let e = parse(
            &reader
                .post(&vote, &json!({"choice_ids":ids}), S::BAD_REQUEST)
                .await
                .body,
        );
        assert_eq!(e["error_code"], "BAD_REQUEST");
    }
    for v in [
        json!({"choice_ids":[]}),
        json!({"choice_ids":[b],"user_id":1}),
    ] {
        reader.post(&vote, &v, S::UNPROCESSABLE_ENTITY).await;
    }
    assert_eq!(parse(&owner.get(&path, S::OK).await)["total_votes"], 0);
    reader.post(&vote, &body, S::OK).await;
    let e = parse(&reader.post(&vote, &body, S::CONFLICT).await.body);
    assert_eq!(e["error_code"], "CONFLICT");
    for _ in 0..2 {
        guest.post(&vote, &json!({"choice_ids":[a]}), S::OK).await;
    }
    for client in [&guest, &reader] {
        for row in [
            parse(&client.get(&path, S::OK).await),
            parse(&client.get(API, S::OK).await)["items"][1].clone(),
        ] {
            assert_eq!(row["total_votes"], 0);
            assert!(row["choices"][0]["votes_count"].is_null());
            assert!(row["choices"][1]["votes_count"].is_null());
        }
    }
    let full = parse(&admin.get(&path, S::OK).await);
    assert_eq!(full["total_votes"], 4);
    assert_eq!(full["choices"][0]["votes_count"], 3);
    assert_eq!(full["choices"][1]["votes_count"], 1);
    assert_eq!(parse(&owner.get(API, S::OK).await)["items"][1], full);
    for _ in 0..2 {
        owner
            .put(
                &path,
                &json!({"is_active":false,"show_results":true}),
                S::OK,
            )
            .await;
    }
    guest.post(&vote, &body, S::BAD_REQUEST).await;
    let ended = parse(&guest.get("/api/voting/polls?is_active=false", S::OK).await);
    assert_eq!(ended["total"], 1);
    assert_eq!(ended["items"][0]["choices"], full["choices"]);
    assert_eq!(ended["items"][0]["total_votes"], 4);
    owner.delete(&path).await;
    guest.get(&path, S::NOT_FOUND).await;
    guest.post(&vote, &body, S::NOT_FOUND).await;
}

#[tokio::test]
async fn voting_staff_permissions_binding_paging_and_partial_updates() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    let (reader, _) = users::add(&owner, "pollreader", "editor").await;
    let path = format!("{API}/1");
    for (m, url) in [
        (Method::POST, API),
        (Method::PUT, &path),
        (Method::DELETE, &path),
    ] {
        for (who, status) in [(&guest, S::UNAUTHORIZED), (&reader, S::FORBIDDEN)] {
            let e = parse(
                &who.request(m.clone(), url, Some(ORIGIN), Some(&input()), status)
                    .await
                    .body,
            );
            assert_eq!(e["success"], false);
        }
        owner
            .request(
                m,
                url,
                Some("https://other.invalid"),
                Some(&input()),
                S::FORBIDDEN,
            )
            .await;
    }
    let mut bound = input();
    bound["post_id"] = json!(1);
    owner.post(API, &bound, S::BAD_REQUEST).await;
    owner
        .post(
            POSTS,
            &json!({"slug":"fixture","title":"Article","body":"Body"}),
            S::CREATED,
        )
        .await;
    bound["description"] = json!("Description");
    let created = parse(&owner.post(API, &bound, S::CREATED).await.body);
    owner.post(API, &input(), S::CREATED).await;
    let list = parse(
        &guest
            .get("/api/voting/polls?page_size=1&page=2", S::OK)
            .await,
    );
    assert_eq!(list["total_pages"], 2);
    assert_eq!(list["items"][0]["id"], created["id"]);
    assert_eq!(
        parse(&guest.get("/api/voting/polls?post_id=1", S::OK).await)["total"],
        1
    );
    for url in [
        "/api/voting/polls?page=-1",
        "/api/voting/polls?page_size=101",
        "/api/voting/polls?post_id=0",
        "/api/voting/polls?is_active=maybe",
    ] {
        guest.get(url, S::UNPROCESSABLE_ENTITY).await;
    }
    for bad in [
        json!({"choices":["a","b"]}),
        json!({"title":null}),
        json!({"show_results":null}),
        json!({"title":"文".repeat(201)}),
        json!({"description":"x".repeat(501)}),
    ] {
        owner.put(&path, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    for choices in [
        json!(["a"]),
        json!(["a", ""]),
        json!(vec!["x"; 21]),
        json!(["a", "x".repeat(201)]),
    ] {
        owner
            .post(
                API,
                &json!({"title":"X","choices":choices}),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
    }
    owner
        .put(
            &path,
            &json!({"post_id":999,"title":"not saved"}),
            S::BAD_REQUEST,
        )
        .await;
    let changed = parse(
        &owner
            .put(&path, &json!({"post_id":null,"description":null}), S::OK)
            .await
            .body,
    );
    assert_eq!(changed["title"], created["title"]);
    assert_eq!(changed["choices"], created["choices"]);
    assert!(changed["post_id"].is_null() && changed["description"].is_null());
    assert_eq!(
        parse(&guest.get("/api/voting/polls?post_id=1", S::OK).await)["total"],
        0
    );
}

#[tokio::test]
async fn voting_forms_create_change_state_edit_and_delete_in_four_languages() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    let path = format!("/en{PAGE}");
    owner
        .submit(
            &path,
            &[("action", "save"), ("title", "Bad"), ("choices", "only")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    owner
        .submit(
            &path,
            &[
                ("action", "save"),
                ("title", "Fixture"),
                ("choices", "One\r\nTwo"),
                ("description", "</textarea><script>unsafe</script>"),
                ("is_active", "on"),
            ],
            S::SEE_OTHER,
        )
        .await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let url = format!("{prefix}{PAGE}");
        guest.get(&url, S::SEE_OTHER).await;
        let html = owner.get(&url, S::OK).await;
        assert!(html.contains("Fixture") && html.contains("One") && html.contains("Two"));
        assert!(html.contains(&format!("action=\"{url}\"")));
        assert!(!html.contains("<script>unsafe"));
    }
    let item = &parse(&owner.get(API, S::OK).await)["items"][0];
    let id = item["id"].to_string();
    let detail = format!("{API}/{id}");
    for action in ["close", "close", "open"] {
        owner
            .submit(&path, &[("action", action), ("id", &id)], S::SEE_OTHER)
            .await;
        assert_eq!(
            parse(&owner.get(&detail, S::OK).await)["is_active"],
            action == "open"
        );
    }
    owner
        .submit(
            &path,
            &[
                ("action", "save"),
                ("id", &id),
                ("title", "Edited"),
                ("allow_multiple", "on"),
            ],
            S::SEE_OTHER,
        )
        .await;
    let changed = parse(&owner.get(&detail, S::OK).await);
    assert_eq!(changed["choices"], item["choices"]);
    assert_eq!(changed["title"], "Edited");
    assert_eq!(changed["allow_multiple"], true);
    owner
        .submit(&path, &[("action", "delete"), ("id", &id)], S::SEE_OTHER)
        .await;
    owner.get(&detail, S::NOT_FOUND).await;
}
