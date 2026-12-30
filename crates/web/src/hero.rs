//! Edit the stored strings directly. Media addresses never become image or frame sources.
use super::{announcements::Panel, *};
use rosetta_database::hero::Hero;

pub const PATH: &str = "/admin/content/hero";

impl Panel for Hero {
    const PATH: &'static str = PATH;
    fn heading(l: Lang) -> &'static str {
        l.text("首页轮播", "Hero slides", "ヒーロースライド", "首頁輪播")
    }
    fn label(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.media_url)
    }
    fn inputs(&self, l: Lang) -> String {
        let types = [
            ("image", l.text("图片", "Image", "画像", "圖片")),
            (
                "video",
                l.text("站内视频", "Local video", "サイト内動画", "站內影片"),
            ),
            ("youtube", "YouTube"),
        ];
        let alignment = [
            ("left", l.text("左", "Left", "左", "左")),
            ("center", l.text("居中", "Center", "中央", "置中")),
            ("right", l.text("右", "Right", "右", "右")),
        ];
        let fields = [
            (
                "title",
                l.text("标题", "Title", "タイトル", "標題"),
                &self.title,
            ),
            (
                "subtitle",
                l.text("副标题", "Subtitle", "サブタイトル", "副標題"),
                &self.subtitle,
            ),
            (
                "cta_text",
                l.text(
                    "主按钮文案",
                    "Primary label",
                    "主ボタンの文言",
                    "主按鈕文案",
                ),
                &self.cta_text,
            ),
            (
                "cta_url",
                l.text("主链接", "Primary link", "主リンク", "主連結"),
                &self.cta_url,
            ),
            (
                "cta_secondary_text",
                l.text(
                    "次按钮文案",
                    "Secondary label",
                    "副ボタンの文言",
                    "次按鈕文案",
                ),
                &self.cta_secondary_text,
            ),
            (
                "cta_secondary_url",
                l.text("次链接", "Secondary link", "副リンク", "次連結"),
                &self.cta_secondary_url,
            ),
        ];
        view!{
            <label>{l.text("媒体类型","Media type","メディアの種類","媒體類型")}
                <select name="media_type">{types.into_iter().map(|(key,text)|view!{<option value=key selected=key==self.media_type>{text}</option>}).collect_view()}</select>
            </label>
            <label>{l.text("媒体地址或视频 ID","Media URL or video ID","メディア URL または動画 ID","媒體網址或影片 ID")}
                <input name="media_url" required maxlength="500" value=&self.media_url/>
            </label>
            <label>{l.text("封面地址","Poster URL","ポスター URL","封面網址")}
                <input name="poster_url" maxlength="500" value=self.poster_url.as_deref().unwrap_or_default()/>
            </label>
            <small>{l.text("标题和按钮文案支持纯文本或四语 JSON。视频请填站内路径。","Use plain text or localized JSON for titles and labels. Video requires a local path.","タイトルと文言はテキストまたは多言語 JSON 形式です。動画にはサイト内パスを指定してください。","標題和按鈕文案支援純文字或四語 JSON。影片請填站內路徑。")}</small>
            {fields.into_iter().map(|(name,text,value)|view!{
                <label>{text}<input name=name value=value.as_deref().unwrap_or_default()/></label>
            }).collect_view()}
            <label>{l.text("遮罩颜色","Overlay color","オーバーレイの色","遮罩顏色")}<input name="overlay_color" type="color" value=&self.overlay_color/></label>
            <label>{l.text("遮罩不透明度 (%)","Overlay opacity (%)","不透明度 (%)","遮罩不透明度 (%)")}<input name="overlay_opacity" type="number" required min="0" max="100" value=self.overlay_opacity/></label>
            <label>{l.text("文字对齐","Alignment","文字揃え","文字對齊")}
                <select name="text_align">{alignment.into_iter().map(|(key,text)|view!{<option value=key selected=key==self.text_align>{text}</option>}).collect_view()}</select>
            </label>
            <label>{l.text("文字颜色","Text color","文字色","文字顏色")}
                <select name="text_color">
                    <option value="light" selected=self.text_color=="light">{l.text("浅色","Light","明色","淺色")}</option>
                    <option value="dark" selected=self.text_color=="dark">{l.text("深色","Dark","暗色","深色")}</option>
                </select>
            </label>
        }.to_html()
    }
}
