use super::*;
use announcements::{Issue, Outcome};
use axum::extract::{ConnectInfo, rejection::JsonRejection};
use navigation::safe_url;
use rosetta_database::{
    friend_links::{FriendLink, Review},
    search_placeholders::{LANGS, List, Row, Translations},
};
use search_placeholders::{Managed, Patch, clean};
use serde_json::Value;
use std::net::SocketAddr;

mod page;

pub(super) fn routes(l: Lang) -> Router<App> {
    search_placeholders::panel::<FriendLink>(l)
        .route(&l.path("/friends"), get(page::show).post(page::submit))
}
pub(super) fn api() -> Router<App> {
    search_placeholders::management::<FriendLink>(
        "/api/friend-links",
        "/api/friend-links/{link_id}",
        "/api/admin/friend-links",
    )
    .route("/api/friend-links", get(public))
    .route("/api/friend-links/apply", post(apply))
}
impl Managed for FriendLink {
    const MISSING: &'static str = "友链不存在";
    const DELETED: &'static str = "友链已删除";
    fn prepare(patch: &mut Patch) -> Outcome<()> {
        for key in ["name", "description"] {
            if let Some(Value::String(s)) = patch.get(key) {
                patch.insert(key.into(), json!({"zh":s,"en":s}));
            }
        }
        if !patch.contains_key("status")
            && let Some(active) = patch.get("is_active").and_then(Value::as_bool)
        {
            patch.insert(
                "status".into(),
                json!(if active { "approved" } else { "pending" }),
            );
        }
        Ok(())
    }
    fn validate(row: &mut Row<Self>, _: &[Row<Self>]) -> Outcome<()> {
        let data = &mut row.data;
        clean(&mut data.name, "name", 200)?;
        if let Some(d) = data.description.as_mut() {
            if d.values().all(|v| v.trim().is_empty()) {
                data.description = None;
            } else {
                clean(d, "description", 1000)?;
            }
        }
        if !safe_url(&data.url, 500, false) {
            return Err(Issue::field("url"));
        }
        if data.logo.as_deref() == Some("") {
            data.logo = None;
        }
        if data
            .logo
            .as_deref()
            .is_some_and(|v| !safe_url(v, 500, true))
        {
            return Err(Issue::field("logo"));
        }
        row.is_active = data.status == Review::Approved;
        Ok(())
    }
}

async fn public(State(s): State<App>) -> Outcome<Json<Vec<Row<FriendLink>>>> {
    let mut links = s.db.site_list::<FriendLink>().await?;
    links.retain(|r| r.data.status == Review::Approved && r.is_active);
    Ok(Json(links))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Application {
    name: String,
    url: String,
    description: Option<String>,
    logo: Option<String>,
    captcha_key: Option<String>,
    captcha_code: Option<String>,
}

impl Application {
    fn check(&self) -> Outcome<()> {
        let plain = |v: &str| !v.contains(['<', '>']) && !v.chars().any(char::is_control);
        if !(2..=100).contains(&self.name.trim().chars().count()) || !plain(&self.name) {
            return Err(Issue::field("name"));
        }
        if self
            .description
            .as_deref()
            .is_some_and(|v| v.chars().count() > 200 || !plain(v))
        {
            return Err(Issue::field("description"));
        }
        if !safe_url(&self.url, 500, false) {
            return Err(Issue::field("url"));
        }
        if self
            .logo
            .as_deref()
            .is_some_and(|v| !safe_url(v, 500, false))
        {
            return Err(Issue::field("logo"));
        }
        if self.captcha_key.as_deref().is_some_and(|s| s.len() > 64)
            || self
                .captcha_code
                .as_deref()
                .is_some_and(|s| s.chars().count() > 10)
        {
            return Err(Issue::field("captcha_code"));
        }
        Ok(())
    }

    fn enqueue(self, list: &mut List<FriendLink>, l: Lang) -> Outcome<Response> {
        if let Some(found) = list
            .items
            .iter()
            .rev()
            .find(|r| r.data.url == self.url && r.data.status != Review::Rejected)
        {
            let message = if found.data.status == Review::Approved {
                "这个地址已经在友情链接里了"
            } else {
                "这个地址已在待审核队列里，管理员会尽快处理"
            };
            return Ok(Json(json!({"id":found.id,"duplicate":true,"status":found.data.status,"message":message})).into_response());
        }
        let translated =
            |s: String| Translations::from([(LANGS[l as usize].into(), s.trim().into())]);
        let row = list.insert(Row {
            created_at: announcements::now()?,
            is_active: false,
            data: FriendLink {
                name: translated(self.name),
                url: self.url,
                description: self
                    .description
                    .filter(|s| !s.trim().is_empty())
                    .map(translated),
                logo: self.logo,
                ..Default::default()
            },
            ..Default::default()
        })?;
        Ok((Status::CREATED,Json(json!({"id":row.id,"status":"pending","duplicate":false,"message":"申请已提交，管理员审核通过后会出现在友链页"}))).into_response())
    }
}

async fn apply(
    State(s): State<App>,
    h: HeaderMap,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    input: std::result::Result<Json<Application>, JsonRejection>,
) -> Outcome<Response> {
    let l = users::language(&h);
    if let Some(response) = comments::friend_links::limit(&s, peer, l).await {
        return Ok(response);
    }
    let Json(data) = input.map_err(|_| Issue::Field("body".into()))?;
    data.check()?;
    let _guard = s.writes.lock().await;
    let snapshot = s.seo_config.read(&s.db).await?;
    if settings::Group::Features.view(&snapshot.site)["enable_friend_apply"] != true {
        return Ok((Status::FORBIDDEN,Json(json!({"success":false,"error_code":"FRIEND_APPLY_DISABLED","message":"本站未开放友情链接申请"}))).into_response());
    }
    if s.current_comment_policy().await?.captcha {
        match s.current(&h).await {
            Ok(_) => {}
            Err(Failure::Unauthorized) => {
                comments::friend_links::verify(
                    &s,
                    data.captcha_key.as_deref().unwrap_or_default(),
                    data.captcha_code.as_deref().unwrap_or_default(),
                )
                .await?
            }
            Err(e) => return Err(e.into()),
        }
    }
    s.db.edit_site_list(|list| data.enqueue(list, l)).await
}
