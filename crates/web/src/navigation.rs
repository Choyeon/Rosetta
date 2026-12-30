use super::*;
use rosetta_database::{
    navigation::Navigation,
    search_placeholders::{LANGS, localized},
};
use search_placeholders::{Panel, translations};

pub(crate) fn blank(l: Lang, enabled: bool) -> impl IntoView {
    view! {<label><input name="target_blank" type="checkbox" checked=enabled/>{l.text("在新窗口打开","Open in a new window","新しいウィンドウで開く","在新視窗開啟")}</label>}
}

impl Panel for Navigation {
    const PATH: &'static str = "/admin/system/navigation";
    const BLANK: bool = true;
    fn heading(l: Lang) -> &'static str {
        l.text("导航管理", "Navigation", "ナビゲーション", "導覽管理")
    }
    fn label(&self, l: Lang) -> &str {
        localized(&self.title, LANGS[l as usize])
    }
    fn inputs(&self, l: Lang) -> String {
        view!{
            {translations("title",l.text("菜单名称","Label","項目名","選單名稱"),&self.title)}
            <label>{l.text("路径或网址","Path or URL","パスまたは URL","路徑或網址")}<input name="url" required maxlength="200" value=self.url.as_str()/></label>
            <label>{l.text("图标","Icon","アイコン","圖示")}<input name="icon" maxlength="100" value=self.icon.as_deref().unwrap_or_default()/></label>
            <label>{l.text("父导航编号","Parent ID","親の番号","上層導覽編號")}<input name="parent_id" type="number" min="1" value=self.parent_id.map(|n|n.to_string())/></label>
            <label>{l.text("位置","Location","配置","位置")}
                <select name="location">
                    <option value="header" selected=self.location=="header">{l.text("页头","Header","ヘッダー","頁首")}</option>
                    <option value="sidebar" selected=self.location=="sidebar">{l.text("侧栏","Sidebar","サイドバー","側欄")}</option>
                    <option value="footer" selected=self.location=="footer">{l.text("页脚","Footer","フッター","頁尾")}</option>
                </select>
            </label>
            {blank(l,self.target_blank)}
        }.to_html()
    }
}
