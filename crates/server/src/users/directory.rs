//! One directory for the native controls, versioned API and old bare page.
use super::*;
use axum::extract::rejection::QueryRejection;
use rosetta_database::UserFilter;
use rosetta_web::Directory;

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Browse {
    page: u32,
    page_size: u32,
    search: String,
    role: String,
    status: String,
    #[serde(deserialize_with = "flag")]
    is_staff: Option<bool>,
    #[serde(deserialize_with = "flag")]
    is_superuser: Option<bool>,
    #[serde(deserialize_with = "flag")]
    is_active: Option<bool>,
    #[serde(deserialize_with = "flag")]
    is_banned: Option<bool>,
}

impl Default for Browse {
    fn default() -> Self {
        Self {
            page: 1,
            page_size: 20,
            search: String::new(),
            role: "all".into(),
            status: "all".into(),
            is_staff: None,
            is_superuser: None,
            is_active: None,
            is_banned: None,
        }
    }
}

type RequestQuery = std::result::Result<Query<Browse>, QueryRejection>;

#[derive(Deserialize)]
pub(super) struct Roster {
    page: Option<u32>,
    page_size: Option<u32>,
    search: Option<String>,
    sort: Option<String>,
    order: Option<String>,
}

pub(super) async fn roster(
    State(s): State<App>,
    _actor: Staff,
    uri: Uri,
    query: std::result::Result<Query<Roster>, QueryRejection>,
) -> Result<Response> {
    let Query(q) = query.map_err(|_| Failure::Invalid)?;
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(20);
    let search = q.search.as_deref().unwrap_or_default();
    if page == 0
        || !(1..=100).contains(&page_size)
        || search.chars().count() > 100
        || search.chars().any(char::is_control)
    {
        return Err(Failure::Invalid);
    }
    let size = i64::from(page_size);
    let (items, total) =
        s.db.staff_directory(
            search,
            q.sort.as_deref().unwrap_or("created_at"),
            q.order.as_deref().unwrap_or("desc") == "desc",
            size,
            (i64::from(page) - 1) * size,
        )
        .await?;
    Ok(page_response(
        items,
        total,
        page,
        page_size,
        uri.path() == "/api/users/",
    ))
}

fn page_response(
    items: impl Serialize,
    total: i64,
    page: u32,
    page_size: u32,
    legacy: bool,
) -> Response {
    let total_pages = total.unsigned_abs().div_ceil(u64::from(page_size));
    let mut data = json!({
        "items": items, "total": total, "page": page,
        "page_size": page_size, "total_pages": total_pages
    });
    if legacy {
        return Json(data).into_response();
    }
    data["more"] = json!(u64::from(page) < total_pages);
    ok(data).into_response()
}

fn parse(query: RequestQuery) -> Result<Browse> {
    let Query(mut q) = query.map_err(|_| Failure::Invalid)?;
    q.search = q.search.trim().to_owned();
    if q.page == 0
        || !(1..=100).contains(&q.page_size)
        || q.search.chars().count() > 256
        || q.search.chars().any(char::is_control)
    {
        return Err(Failure::Invalid);
    }
    Ok(q)
}

fn flag<'de, D: serde::Deserializer<'de>>(input: D) -> std::result::Result<Option<bool>, D::Error> {
    let value = String::deserialize(input)?;
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" | "y" | "t" => Ok(Some(true)),
        "false" | "0" | "off" | "no" | "n" | "f" => Ok(Some(false)),
        _ => Err(serde::de::Error::custom("invalid boolean")),
    }
}

impl Browse {
    fn filter(&self) -> Result<UserFilter<'_>> {
        let mut f = UserFilter {
            search: &self.search,
            is_staff: self.is_staff,
            is_superuser: self.is_superuser,
            is_active: self.is_active,
            is_banned: self.is_banned,
            role: None,
        };
        match self.role.as_str() {
            "" | "all" => {}
            "superuser" | "super_admin" => f.role = Some(Role::SuperAdmin),
            "staff" => f.role = Some(Role::Admin),
            "normal" if f.is_staff != Some(true) => f.is_staff = Some(false),
            "normal" => return Err(Failure::Invalid),
            name => f.role = Some(role(name)?),
        }
        // Never silently override an explicit flag with a contradictory shortcut.
        match self.status.as_str() {
            "" | "all" => {}
            "active" if f.is_active != Some(false) && f.is_banned != Some(true) => {
                f.is_active = Some(true);
                f.is_banned = Some(false);
            }
            "inactive" if f.is_active != Some(true) => f.is_active = Some(false),
            "banned" if f.is_banned != Some(false) => f.is_banned = Some(true),
            _ => return Err(Failure::Invalid),
        }
        Ok(f)
    }

    async fn fetch(&self, s: &Service) -> Result<(Vec<User>, i64)> {
        let size = i64::from(self.page_size);
        Ok(s.db
            .user_directory(self.filter()?, size, (i64::from(self.page) - 1) * size)
            .await?)
    }

    async fn json(&self, s: &Service, legacy: bool) -> Result<Response> {
        let (items, total) = self.fetch(s).await?;
        if !legacy && items.is_empty() && self.page > 1 {
            return Err(Failure::Missing);
        }
        Ok(page_response(
            items.iter().map(profile).collect::<Vec<_>>(),
            total,
            self.page,
            self.page_size,
            legacy,
        ))
    }

    fn view(&self, total: i64) -> Directory<'_> {
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        let flags: Vec<_> = [
            ("is_staff", self.is_staff),
            ("is_superuser", self.is_superuser),
            ("is_active", self.is_active),
            ("is_banned", self.is_banned),
        ]
        .into_iter()
        .filter_map(|(key, value)| value.map(|v| (key, v)))
        .collect();
        for &(key, value) in &flags {
            params.append_pair(key, if value { "true" } else { "false" });
        }
        if !self.search.is_empty() {
            params.append_pair("search", &self.search);
        }
        if self.role != "all" {
            params.append_pair("role", &self.role);
        }
        if self.status != "all" {
            params.append_pair("status", &self.status);
        }
        if self.page_size != 20 {
            params.append_pair("page_size", &self.page_size.to_string());
        }
        let query = params.finish();
        let mut path = String::from("/admin/users");
        if !query.is_empty() {
            path.push('?');
            path.push_str(&query);
        }
        Directory {
            search: &self.search,
            role: &self.role,
            status: &self.status,
            flags,
            path,
            page: self.page,
            page_size: self.page_size,
            total,
        }
    }
}

pub(super) async fn list(
    State(s): State<App>,
    _actor: Staff,
    query: RequestQuery,
) -> Result<Response> {
    parse(query)?.json(&s, false).await
}

pub(super) async fn legacy(
    State(s): State<App>,
    _actor: Staff,
    query: RequestQuery,
) -> Result<Response> {
    parse(query)?.json(&s, true).await
}

pub(super) async fn index(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    query: RequestQuery,
) -> Result<Response> {
    let result = match parse(query) {
        Ok(q) => render(&s, l, actor, q, None).await,
        Err(e) => Err(e),
    };
    match result {
        Err(e @ (Failure::Invalid | Failure::InvalidRole)) => {
            Ok((e.details().0, Html(s.page(l).access_notice(e.message(l)))).into_response())
        }
        other => other,
    }
}

pub(super) async fn render(
    s: &Service,
    l: Lang,
    actor: Staff,
    q: Browse,
    error: Option<Failure>,
) -> Result<Response> {
    let (items, total) = q.fetch(s).await?;
    if items.is_empty() && q.page > 1 {
        return Ok(public::not_found(s, l));
    }
    Ok((
        error.map_or(Status::OK, |e| e.details().0),
        Html(s.page(l).users(
            &items,
            q.view(total),
            actor.superuser.then_some(actor.id),
            error.map(|e| e.message(l)),
        )),
    )
        .into_response())
}
