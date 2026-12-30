use super::*;

type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

async fn render(
    s: App,
    l: Lang,
    headers: HeaderMap,
    peer: Peer,
    receipt: Option<Status>,
) -> Outcome<Response> {
    let snapshot = s.seo_config.read(&s.db).await?;
    let enabled = settings::Group::Features.view(&snapshot.site)["enable_friend_apply"] == true;
    let mut challenge = None;
    if enabled && s.current_comment_policy().await?.captcha {
        match s.current(&headers).await {
            Ok(_) => {}
            Err(Failure::Unauthorized) => {
                match comments::friend_links::challenge(&s, peer, l).await {
                    Ok(key) => challenge = Some(key),
                    Err(response) => return Ok(response),
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
    let Json(rows) = public(State(s.clone())).await?;
    let links: Vec<_> = rows
        .into_iter()
        .map(|row| row.data)
        .filter(|item| safe_url(&item.url, 500, false))
        .collect();
    let html = s
        .page(l)
        .friends(&links, enabled, challenge, receipt.map(|s| s.as_u16()));
    let status = receipt
        .filter(|status| !status.is_success())
        .unwrap_or(Status::OK);
    Ok((status, Html(html)).into_response())
}

pub(super) async fn show(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    peer: Peer,
) -> Outcome<Response> {
    render(s, l, headers, peer, None).await
}

pub(super) async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    mut headers: HeaderMap,
    peer: Peer,
    Form(mut data): Form<Application>,
) -> Outcome<Response> {
    headers.insert(
        header::ACCEPT_LANGUAGE,
        HeaderValue::from_static(LANGS[l as usize]),
    );
    data.logo = data.logo.filter(|v| !v.is_empty());
    let response = apply(State(s.clone()), headers.clone(), peer, Ok(Json(data)))
        .await
        .unwrap_or_else(IntoResponse::into_response);
    if response.status().is_server_error() {
        return Ok(response);
    }
    let mut page = render(s, l, headers, peer, Some(response.status())).await?;
    if let Some(delay) = response.headers().get(header::RETRY_AFTER) {
        page.headers_mut()
            .insert(header::RETRY_AFTER, delay.clone());
    }
    Ok(page)
}
