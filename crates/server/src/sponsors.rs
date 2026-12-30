use super::*;
use rosetta_database::sponsors::{Donate, Donor};

pub(super) fn api() -> Router<App> {
    Router::new().route("/api/sponsors", get(list))
}
pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new().route(&l.path("/sponsor"), get(page))
}

async fn projection(s: &Service) -> Result<Donate> {
    let mut data = s.db.donations().await?;
    for row in &mut data.sponsors {
        if !navigation::safe_url(&row.avatar, 500, true) {
            row.avatar.clear();
        }
    }
    Ok(data)
}
async fn list(State(s): State<App>) -> Result<Json<Vec<Donor>>> {
    Ok(Json(projection(&s).await?.sponsors))
}
async fn page(State(s): State<App>, Extension(l): Extension<Lang>) -> Result<Html<String>> {
    Ok(Html(s.page(l).sponsors(&projection(&s).await?)))
}
