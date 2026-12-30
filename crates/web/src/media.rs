use super::*;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rosetta_database::{MediaPage, MediaRecord};

fn media_url(media: &MediaRecord) -> String {
    format!("/media/{}/{}", media.category, media.storage_name)
}

fn media_nav(lang: Lang, current: &str) -> impl IntoView {
    view! {
        <nav class="sections" aria-label=lang.text("媒体管理", "Media", "メディア", "媒體管理")>
            <a href=lang.path("/admin")>{lang.text("文章", "Posts", "記事", "文章")}</a>
            <a href=lang.path("/admin/media/library") aria-current=(current == "library").then_some("page")>
                {lang.text("媒体库", "Media library", "メディアライブラリ", "媒體庫")}
            </a>
            <a href=lang.path("/admin/media/gallery") aria-current=(current == "gallery").then_some("page")>
                {lang.text("图片目录", "Gallery", "ギャラリー", "圖片目錄")}
            </a>
        </nav>
    }
}

fn search_path(path: &str, search: &str) -> String {
    if search.is_empty() {
        return path.into();
    }
    format!(
        "{path}?search={}",
        utf8_percent_encode(search, NON_ALPHANUMERIC)
    )
}

fn search_form<'a>(
    l: Lang,
    path: &str,
    search: &'a str,
    selected: Option<i64>,
) -> impl IntoView + use<'a> {
    let label = l.text("搜索媒体", "Search media", "メディアを検索", "搜尋媒體");
    view! {
        <form class="row" action=l.path(path) method="get" role="search">
            {selected.map(|id| view!{<input type="hidden" name="album" value=id/>})}
            <input type="search" name="search" value=search aria-label=label/>
            <button type="submit">{label}</button>
        </form>
    }
}

fn edit_form(l: Lang, item: &MediaRecord) -> impl IntoView {
    let path = format!("/admin/media/library/{}", item.id);
    view! {
        <details>
            <summary>{l.text("管理", "Manage", "管理", "管理")}</summary>
            <form method="post" action=l.path(&path)>
                <label>{l.text("标题", "Title", "タイトル", "標題")}
                    <input name="title" maxlength="200" value=item.title.as_deref().unwrap_or_default()/>
                </label>
                <label>{l.text("替代文本", "Alt text", "代替テキスト", "替代文字")}
                    <input name="alt_text" maxlength="500" value=item.alt_text.as_deref().unwrap_or_default()/>
                </label>
                <label>{l.text("描述", "Description", "説明", "說明")}
                    <textarea name="description" maxlength="2000">{item.description.as_deref().unwrap_or_default()}</textarea>
                </label>
                <button type="submit">{l.text("保存", "Save", "保存", "儲存")}</button>
            </form>
            <details>
                <summary>{l.text("删除文件", "Delete file", "ファイルを削除", "刪除檔案")}</summary>
                <form method="post" action=l.path(&format!("{path}/delete"))>
                    <button type="submit" class="danger">{l.text("确认永久删除", "Delete permanently", "完全に削除する", "確認永久刪除")}</button>
                </form>
            </details>
        </details>
    }
}

impl Page<'_> {
    pub fn media_library(self, page: &MediaPage, search: &str, number: u32, more: bool) -> String {
        let lang = self.lang;
        let path = "/admin/media/library";
        let filtered = search_path(path, search);
        let items = &page.items;
        let title = lang.text("媒体库", "Media library", "メディアライブラリ", "媒體庫");
        let empty = lang.text(
            "媒体库还是空的。",
            "The media library is empty.",
            "メディアライブラリは空です。",
            "媒體庫目前是空的。",
        );
        let rows = items.iter().map(|media| {
            let url = media_url(media);
            view! {
                <li>
                    <div>
                        <a href=url.clone()>{media.filename.as_str()}</a>
                        <div class="meta">{media.file_type.as_str()} {" · "} {media.file_size} {" bytes"}</div>
                    </div>
                    {media.title.as_deref().map(|value| view! { <small>{value}</small> })}
                    {edit_form(lang, media)}
                </li>
            }
        }).collect_view();
        let content = view! {
            <section class="manager">
                {media_nav(lang, "library")}
                <div class="row"><h1>{title}<small>{page.total}</small></h1></div>
                <form method="post" action=lang.path(path) enctype="multipart/form-data" class="row">
                    <label>{lang.text("选择文件（最多 20 MiB）","Choose a file (up to 20 MiB)","ファイルを選択（20 MiB まで）","選擇檔案（最多 20 MiB）")}
                        <input type="file" name="file" required/>
                    </label>
                    <button type="submit">{lang.text("上传", "Upload", "アップロード", "上傳")}</button>
                </form>
                {search_form(lang, path, search,None)}
                {items.is_empty().then(|| view! { <p class="empty">{empty}</p> })}
                <ul>{rows}</ul>
                <div inner_html=pagination(lang,&filtered,number,more)></div>
            </section>
        }
        .to_html();
        self.document_with_links(
            path,
            title,
            Scope::Admin,
            content,
            None,
            &list_path(&filtered, number),
        )
    }

    pub fn media_gallery(
        self,
        page: &MediaPage,
        search: &str,
        number: u32,
        more: bool,
        manager: &gallery::GalleryManager,
    ) -> String {
        let lang = self.lang;
        let path = "/admin/media/gallery";
        let mut filtered = search_path(path, search);
        let selected = manager.selected.as_ref().map(|s| s.album.id);
        if let Some(id) = selected {
            filtered.push_str(&format!(
                "{}album={id}",
                if search.is_empty() { "?" } else { "&" }
            ));
        }
        let items = &page.items;
        let title = lang.text("图片目录", "Gallery", "ギャラリー", "圖片目錄");
        let empty = lang.text(
            "还没有图片。",
            "There are no images yet.",
            "画像はまだありません。",
            "還沒有圖片。",
        );
        let cards = items.iter().map(|media| {
            let url = media_url(media);
            let alt = media.alt_text.as_deref().unwrap_or(&media.filename);
            view! {
                <figure class="card-surface">
                    <img loading="lazy" src=url.clone() alt=alt/>
                    <figcaption><a href=url.clone()>{media.title.as_deref().unwrap_or(&media.filename)}</a></figcaption>
                    {selected.map(|id| gallery::add_button(lang,id,url))}
                </figure>
            }
        }).collect_view();
        let content = view! {
            <section class="manager">
                {media_nav(lang, "gallery")}
                <div inner_html=manager.render(lang)></div>
                <div class="row"><h2>{title}<small>{page.total}</small></h2></div>
                {search_form(lang, path, search,selected)}
                {items.is_empty().then(|| view! { <p class="empty">{empty}</p> })}
                <div class="media-grid">{cards}</div>
                <div inner_html=pagination(lang,&filtered,number,more)></div>
            </section>
        }
        .to_html();
        self.document_with_links(
            path,
            title,
            Scope::Admin,
            content,
            None,
            &list_path(&filtered, number),
        )
    }
}
