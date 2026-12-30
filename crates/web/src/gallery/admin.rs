use super::*;

const PATH: &str = "/admin/media/gallery";

pub struct SelectedAlbum {
    pub album: Album,
    pub photos: GalleryPage<Photo>,
}

pub struct GalleryManager {
    pub albums: GalleryPage<Album>,
    pub selected: Option<SelectedAlbum>,
}

pub(crate) fn add_button(l: Lang, id: i64, url: String) -> impl IntoView {
    view! {
        <form method="post" action=l.path(&format!("{PATH}/photos"))>
            <input type="hidden" name="album_id" value=id/>
            <input type="hidden" name="url" value=url/>
            <button>{l.text("加入当前相册","Add to this album","このアルバムに追加","加入目前相簿")}</button>
        </form>
    }
}

fn fields<'a>(
    l: Lang,
    title: Option<&'a str>,
    description: Option<&'a str>,
    order: i64,
    required: bool,
) -> impl IntoView + use<'a> {
    view! {
        <label>{l.text("标题","Title","タイトル","標題")}<input name="title" maxlength="200" required=required value=title.unwrap_or_default()/></label>
        <label>{l.text("说明","Description","説明","說明")}<textarea name="description" maxlength="2000">{textarea_value(description.unwrap_or_default())}</textarea></label>
        <label>{l.text("排序","Order","表示順","排序")}<input type="number" required min="0" name="sort_order" value=order/></label>
    }
}

fn album_form(l: Lang, a: Option<&Album>) -> String {
    let path = a.map_or_else(
        || format!("{PATH}/albums"),
        |a| format!("{PATH}/albums/{}", a.id),
    );
    let public = a.is_none_or(|a| a.is_published);
    view!{
        <form class="gallery-fields" method="post" action=l.path(&path)>
            {fields(l,a.map(|a|a.title.as_str()),a.and_then(|a|a.description.as_deref()),a.map_or(0,|a|a.sort_order),true)}
            <label>{l.text("封面地址（留空使用首图）","Cover URL (blank for first photo)","表紙の URL（空欄は先頭の写真）","封面網址（留空使用首圖）")}
                <input name="cover" maxlength="500" value=a.and_then(|a|a.cover.as_deref()).unwrap_or_default()/>
            </label>
            <label>{l.text("可见性","Visibility","公開設定","可見性")}
                <select name="is_published">
                    <option value="true" selected=public>{l.text("公开","Public","公開","公開")}</option>
                    <option value="false" selected=!public>{l.text("未公开","Private","非公開","未公開")}</option>
                </select>
            </label>
            <button>{l.text("保存相册","Save album","保存","儲存相簿")}</button>
        </form>
    }.to_html()
}

fn pager<T>(l: Lang, page: &GalleryPage<T>, query: &str) -> String {
    let link = |n: i64| l.path(&format!("{PATH}?{query}={n}"));
    view!{<div class="pagination">
        {(page.page>1).then(||view!{<a rel="prev" href=link(page.page-1)>{l.text("上一页","Previous","前へ","上一頁")}</a>})}
        {(page.page<page.total_pages).then(||view!{<a rel="next" href=link(page.page+1)>{l.text("下一页","Next","次へ","下一頁")}</a>})}
    </div>}.to_html()
}

fn edit_photo(l: Lang, p: &Photo) -> String {
    let path = format!("{PATH}/photos/{}", p.id);
    let save = l.text("保存", "Save", "保存", "儲存");
    view!{
        <section class="gallery-photo">
            <a href=p.url.as_str()><img loading="lazy" src=p.thumbnail_url.as_deref().unwrap_or(&p.url) alt=p.title.as_deref().unwrap_or("")/></a>
            <label class="gallery-check">
                <input type="checkbox" form="remove-photos" name="ids" value=p.id/>
                {l.text("选择","Select","選択","選取")}" #"{p.id}" "{p.title.as_deref()}
            </label>
            <form method="post" action=l.path(&format!("{path}/cover"))>
                <button class="plain">{l.text("设为封面","Use as cover","表紙に設定","設為封面")}</button>
            </form>
            <details><summary>{l.text("编辑照片","Edit photo","写真の編集","編輯照片")}</summary>
                <form method="post" action=l.path(&path) class="gallery-fields">
                    {fields(l,p.title.as_deref(),p.description.as_deref(),p.sort_order,false)}
                    <label>"URL"<input name="url" required maxlength="500" value=p.url.as_str()/></label>
                    <label>{l.text("相册编号","Album ID","アルバム番号","相簿編號")}<input type="number" name="album_id" min="1" required value=p.album_id/></label>
                    <button>{save}</button>
                </form>
            </details>
        </section>
    }.to_html()
}

impl SelectedAlbum {
    fn render(&self, l: Lang) -> String {
        let a = &self.album;
        let path = format!("{PATH}/albums/{}", a.id);
        let photos = self
            .photos
            .items
            .iter()
            .map(|p| edit_photo(l, p))
            .collect::<String>();
        view!{
            <section class="album-detail">
                <h2>{a.title.as_str()}<small>" #"{a.id}" · "{a.photo_count}</small></h2>
                <details><summary>{l.text("编辑相册","Edit album","アルバムを編集","編輯相簿")}</summary>
                    <div inner_html=album_form(l,Some(a))></div>
                </details>
                <details><summary>{l.text("删除相册","Delete album","アルバムを削除","刪除相簿")}</summary>
                    <form method="post" action=l.path(&format!("{path}/delete"))>
                        <button class="danger">{l.text("确认删除相册及照片记录","Delete album and photo records","アルバムと写真の記録を削除","確認刪除相簿及照片紀錄")}</button>
                    </form>
                </details>
                <form method="post" action=l.path(&format!("{path}/upload")) enctype="multipart/form-data" class="gallery-fields">
                    <label>{l.text("上传图片","Upload image","写真をアップロード","上傳圖片")}<input type="file" name="file" accept="image/*" required/></label>
                    <button>{l.text("上传并加入","Upload and add","アップロードして追加","上傳並加入")}</button>
                </form>
                <form method="post" action=l.path(&format!("{PATH}/photos")) class="gallery-fields">
                    <input type="hidden" name="album_id" value=a.id/>
                    <input type="hidden" name="sort_order" value=a.photo_count/>
                    <label>{l.text("图片地址","Image URL","写真の URL","圖片網址")}<input name="url" required maxlength="500"/></label>
                    <button>{l.text("添加照片","Add photo","写真を追加","新增照片")}</button>
                </form>
                <div class="album-grid" inner_html=photos></div>
                {(!self.photos.items.is_empty()).then(||view!{
                    <details><summary>{l.text("删除选中照片","Remove selected photos","選択した写真を削除","刪除選取照片")}</summary>
                        <form id="remove-photos" method="post" action=l.path(&format!("{PATH}/photos/batch"))>
                            <input type="hidden" name="album_id" value=a.id/>
                            <button class="danger">{l.text("确认移除，保留媒体文件","Confirm removal and keep media files","元ファイルを残して削除","確認移除，保留媒體檔案")}</button>
                        </form>
                    </details>
                })}
                <div inner_html=pager(l,&self.photos,&format!("album={}&photos_page",a.id))></div>
            </section>
        }.to_html()
    }
}

impl GalleryManager {
    pub(crate) fn render(&self, l: Lang) -> String {
        let cards=self.albums.items.iter().map(|a|{
            let href=l.path(&format!("{PATH}?album={}&albums_page={}",a.id,self.albums.page));
            view!{<div>
                {card(a,href)}
                <small>"#"{a.id}" · "{if a.is_published{l.text("公开","Public","公開","公開")}else{l.text("未公开","Private","非公開","未公開")}}</small>
            </div>}
        }).collect_view();
        view!{<section class="gallery">
            <h1>{l.text("相册管理","Manage albums","アルバム管理","相簿管理")}</h1>
            <a href=l.path("/gallery")>{l.text("查看图库","View gallery","ギャラリーを見る","查看圖庫")}</a>
            <details><summary>{l.text("新建相册","New album","アルバムを作成","新增相簿")}</summary>
                <div inner_html=album_form(l,None)></div>
            </details>
            <div class="album-grid">{cards}</div>
            <div inner_html=pager(l,&self.albums,"albums_page")></div>
            {self.selected.as_ref().map(|s|view!{<div inner_html=s.render(l)></div>})}
        </section>}.to_html()
    }
}
