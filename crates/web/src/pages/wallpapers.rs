use super::*;

pub const WALLPAPERS: &str = "/wallpapers";

pub(super) fn title(l: Lang) -> &'static str {
    l.text("每日壁纸", "Daily wallpapers", "日替わり壁紙", "每日桌布")
}

pub struct Wallpaper<'a> {
    pub date: &'a str,
    pub title: &'a str,
    pub credit: &'a str,
    pub image: String,
    pub available: bool,
}

impl Page<'_> {
    pub fn wallpapers(self, archive: Option<&[Wallpaper<'_>]>) -> String {
        let l = self.lang;
        let rows = archive.unwrap_or_default();
        let scope = if rows.iter().any(|w| w.available) {
            Scope::Public
        } else {
            Scope::Preview
        };
        let cards = rows.iter().map(|w| {
            let label = if w.title.is_empty() { w.date } else { w.title };
            view!{
                <article class="album-card">
                    <img loading="lazy" src=w.image.as_str() alt=label/>
                    <strong>{label}</strong>
                    <time datetime=w.date>{w.date}</time>
                    {(!w.credit.is_empty() && w.credit!=label).then(||view!{<p>{w.credit}</p>})}
                    {w.available.then(||view!{
                        <a href=w.image.as_str() download=format!("bing-{}",w.date)>{l.text("下载壁纸","Download","ダウンロード","下載桌布")}</a>
                    })}
                    {(!w.available).then(||view!{<p role="status">{l.text("本地图片不可用","Image unavailable offline","ローカル画像がありません","本機圖片無法使用")}</p>})}
                </article>
            }
        }).collect_view();
        let html = view!{
            <section class="index gallery">
                <h1>{title(l)}</h1>
                <nav class="post-filters">
                    <a href=l.path("/gallery")>{l.text("图库","Gallery","ギャラリー","圖庫")}</a>
                    {archive.is_some().then(||view!{<a href=l.path(WALLPAPERS)>{l.text("刷新归档","Refresh archive","再読み込み","重新整理")}</a>})}
                </nav>
                {archive.is_none().then(||view!{<p class="empty">{l.text("壁纸功能已关闭。","Wallpapers are disabled.","壁紙は無効です。","桌布功能已關閉。")}</p>})}
                {archive.is_some_and(|items|items.is_empty()).then(||view!{
                    <p class="empty">{l.text("离线归档中暂无壁纸。","No wallpapers in the offline archive.","オフラインの壁紙はまだありません。","離線歸檔中暫無桌布。")}</p>
                })}
                <div class="album-grid">{cards}</div>
            </section>
        }.to_html();
        self.document(WALLPAPERS, title(l), scope, html)
    }
}
