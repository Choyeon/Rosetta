//! Localized, server-rendered album links and single-photo views.
use super::*;
use rosetta_database::gallery::{Album, GalleryPage, Photo};

mod admin;
pub(super) use admin::add_button;
pub use admin::{GalleryManager, SelectedAlbum};

fn card(a: &Album, href: String) -> impl IntoView + use<'_> {
    view! {
        <a class="album-card" href=href>
            {a.cover.as_deref().map(|src|view!{<img loading="lazy" src=src alt=""/>})}
            {a.cover.is_none().then(||view!{<span class="album-placeholder" aria-hidden="true">"◇"</span>})}
            <strong>{a.title.as_str()}</strong>
            <small>{a.photo_count}</small>
            {a.description.as_deref().map(|d|view!{<p>{d}</p>})}
        </a>
    }
}

fn album_path(page: u32, id: i64) -> String {
    let path = list_path("/gallery", page);
    let join = if page > 1 { '&' } else { '?' };
    format!("{path}{join}album={id}")
}

fn opened(l: Lang, page: u32, a: &Album, photos: &[Photo], position: Option<usize>) -> String {
    let path = album_path(page, a.id);
    let close = l.text("返回相册", "Back to album", "アルバムへ", "返回相簿");
    let photo_url = |n: usize| l.path(&format!("{path}&photo={n}"));
    let image = position
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| photos.get(i).map(|p| (i, p)));
    let viewer=image.map(|(i,p)|view!{
        <figure class="gallery-viewer">
            <nav>
                {(i>0).then(||view!{<a href=photo_url(i)>{l.text("上一张","Previous","前の写真","上一張")}</a>})}
                <a href=l.path(&path)>{close}</a>
                <span>{i+1}" / "{photos.len()}</span>
                {(i+1<photos.len()).then(||view!{<a href=photo_url(i+2)>{l.text("下一张","Next","次の写真","下一張")}</a>})}
            </nav>
            <a href=p.url.as_str()><img src=p.url.as_str() alt=p.title.as_deref().unwrap_or(&a.title)/></a>
            <figcaption>{p.title.as_deref()}<p>{p.description.as_deref()}</p></figcaption>
        </figure>
    });
    let grid=photos.iter().enumerate().map(|(i,p)|view!{
        <a class="album-card" href=photo_url(i+1)>
            <img loading="lazy" src=p.thumbnail_url.as_deref().unwrap_or(&p.url) alt=p.title.as_deref().unwrap_or(&a.title)/>
            <strong>{p.title.as_deref()}</strong><small>{i+1}</small>
        </a>
    }).collect_view();
    view!{
        <section class="album-detail">
            <a href=l.path(&list_path("/gallery",page))>{l.text("所有相册","All albums","すべてのアルバム","所有相簿")}</a>
            <h2><a href=l.path(&path)>{a.title.as_str()}</a></h2>
            <p>{a.description.as_deref()}</p>
            {viewer}
            {photos.is_empty().then(||view!{<p>{l.text("暂无照片","No photos yet","写真はありません","暫無照片")}</p>})}
            <div class="album-grid">{grid}</div>
        </section>
    }.to_html()
}

impl Page<'_> {
    pub fn gallery(
        self,
        albums: &GalleryPage<Album>,
        selected: Option<(&Album, &[Photo])>,
        position: Option<usize>,
    ) -> String {
        let l = self.lang;
        let title = l.text("图库", "Gallery", "ギャラリー", "圖庫");
        let page = albums.page as u32;
        let path = list_path("/gallery", page);
        let mut switch_path = path.clone();
        let detail = selected
            .map(|(a, photos)| {
                switch_path = album_path(page, a.id);
                if let Some(n) = position.filter(|n| *n > 0 && *n <= photos.len()) {
                    switch_path.push_str(&format!("&photo={n}"));
                }
                opened(l, page, a, photos, position)
            })
            .unwrap_or_default();
        let cards = albums
            .items
            .iter()
            .map(|a| card(a, l.path(&album_path(page, a.id))))
            .collect_view();
        let more = albums.page < albums.total_pages && page < u32::MAX;
        let content=view!{
            <section class="index gallery">
                <h1>{title}</h1>
                <div inner_html=detail></div>
                {albums.items.is_empty().then(||view!{<p class="empty">{l.text("还没有公开相册。","No public albums yet.","公開アルバムはありません。","還沒有公開相簿。")}</p>})}
                <div class="album-grid">{cards}</div>
                <div inner_html=pagination(l,"/gallery",page,more)></div>
            </section>
        }.to_html();
        self.document_with_links(&path, title, Scope::Public, content, None, &switch_path)
    }
}
