//! Only an authenticated page carries the form and the reader's saved state.
use super::*;
use rosetta_database::{Favorite, FavoriteFolder, FavoritePage};

pub(super) fn title(l: Lang) -> &'static str {
    l.text("我的收藏", "My favorites", "お気に入り", "我的收藏")
}

fn remove(l: Lang) -> &'static str {
    l.text(
        "取消收藏",
        "Remove from favorites",
        "お気に入りから削除",
        "取消收藏",
    )
}

pub(super) fn controls(l: Lang, post: &Post, actions: ArticleActions<'_>) -> String {
    let label = l.text("收藏", "Save to favorites", "お気に入りに追加", "收藏");
    let login = l.text(
        "登录后收藏",
        "Sign in to save",
        "ログインして保存",
        "登入後收藏",
    );
    view! {
        <div class="article-favorites">
            {actions.reader.map(|(stamp,state)|view!{
                <form method="post" action=l.path("/account/favorites") data-favorite-form=""
                    data-add=label data-remove=remove(l) data-error=likes::retry_label(l)>
                    <input type="hidden" name="slug" value=post.slug.as_str()/>
                    <input type="hidden" name="confirm" value=stamp/>
                    <input type="hidden" name="favorited" value=(!state.favorited).to_string()/>
                    <button type="submit" class="secondary" aria-pressed=state.favorited.to_string()>
                        <svg aria-hidden="true" width="16" height="18" viewBox="0 0 16 18" stroke="currentColor" stroke-width="1.5" fill="none">
                            <path d="M2 2h12v14l-6-4-6 4Z" stroke-linejoin="round"/>
                        </svg>
                        <span>{if state.favorited {remove(l)} else {label}}</span>
                    </button>
                </form>
            })}
            {actions.reader.is_none().then(||view!{<a class="secondary" href=l.path("/login")>{login}</a>})}
            <span class="error" role="alert"></span>
        </div>
    }.to_html()
}

const PAGE: &str = "/account/favorites";

pub fn favorites_path(folder: i64) -> String {
    if folder > 0 {
        format!("{PAGE}?folder={folder}")
    } else {
        PAGE.into()
    }
}

fn folder_controls(
    l: Lang,
    folders: &[FavoriteFolder],
    filter: i64,
    page: u32,
    confirm: impl Fn(i64, &str) -> String,
) -> String {
    let all = l.text("全部", "All", "すべて", "全部");
    let manage = l.text(
        "管理收藏夹",
        "Manage folders",
        "フォルダー管理",
        "管理收藏夾",
    );
    let new_name = l.text(
        "新收藏夹名称",
        "New folder name",
        "新しいフォルダー名",
        "新收藏夾名稱",
    );
    let create = l.text("新建收藏夹", "Create folder", "作成", "新增收藏夾");
    let rename = l.text("改名", "Rename", "名前を変更", "改名");
    let delete = l.text("删除", "Delete", "削除", "刪除");
    let hint = l.text(
        "名称最多 100 字。删除收藏夹后，文章和私人备注会保留在未归类中。",
        "Use up to 100 characters. Deleting a folder keeps its posts and private notes in Unfiled.",
        "名前は100文字以内です。削除したフォルダーの記事とメモは未分類に残ります。",
        "名稱最多 100 字。刪除收藏夾後，文章和私人備註會保留在未分類中。",
    );
    let endpoint = l.path("/account/favorites/folders");
    let fields = |id: i64, name: &str| {
        view! {
            <input type="hidden" name="id" value=id.to_string()/>
            <input type="hidden" name="page" value=page.to_string()/>
            <input type="hidden" name="filter" value=filter.to_string()/>
            <input type="hidden" name="folder_confirm" value=confirm(id,name)/>
        }
    };
    view!{
        <div class="folder-filters">
            <a href=l.path(PAGE) aria-current=(filter==0).then_some("page")>{all}</a>
            {folders.iter().map(|d|view!{
                <a href=l.path(&favorites_path(d.id)) aria-current=(filter==d.id).then_some("page")>
                    <bdi>{d.name.as_str()}</bdi><span>{d.count}</span>
                </a>
            }).collect_view()}
        </div>
        <details class="folder-manager">
            <summary>{manage}</summary>
            <p class="muted">{hint}</p>
            <form method="post" action=endpoint.as_str() class="folder-create">
                {fields(0,"")}
                <input name="name" required dir="auto" placeholder=new_name aria-label=new_name/>
                <button class="primary" name="action" value="create">{create}</button>
            </form>
            {folders.iter().map(|d|view!{
                <form method="post" action=endpoint.as_str() class="folder-change">
                    {fields(d.id,&d.name)}
                    <input name="name" required dir="auto" aria-label=format!("{rename} · {}",d.name) value=d.name.as_str()/>
                    <button class="secondary" name="action" value="rename">{rename}</button>
                    <button class="danger" formnovalidate name="action" value="delete"
                        aria-label=format!("{delete} · {}",d.name)>{delete}</button>
                </form>
            }).collect_view()}
        </details>
    }.to_html()
}

impl Page<'_> {
    pub fn favorites(
        self,
        list: &FavoritePage,
        page: u32,
        folders: &[FavoriteFolder],
        filter: i64,
        confirm: impl Fn(&Favorite) -> String,
        folder_confirm: impl Fn(i64, &str) -> String,
    ) -> String {
        let l = self.lang;
        let path = favorites_path(filter);
        let controls = folder_controls(l, folders, filter, page, folder_confirm);
        let unfiled = l.text("未归类", "Unfiled", "未分類", "未分類");
        let move_to = l.text("移至收藏夹", "Move to folder", "移動先", "移至收藏夾");
        let apply = l.text("移动", "Move", "移動", "移動");
        let empty = l.text(
            "还没有可显示的收藏文章。",
            "No saved posts to show yet.",
            "表示できるお気に入りはありません。",
            "還沒有可顯示的收藏文章。",
        );
        let saved = l.text("收藏于", "Saved", "保存日", "收藏於");
        let add_note = l.text("添加备注", "Add note", "メモを追加", "新增備註");
        let edit_note = l.text("编辑备注", "Edit note", "メモを編集", "編輯備註");
        let label = l.text("私人备注", "Private note", "自分用メモ", "私人備註");
        let hint = l.text(
            "仅自己可见，最多 4096 字。留空保存即可清除。",
            "Only you can see this note. Up to 4096 characters. Save a blank note to clear it.",
            "自分だけに表示されます。4096 文字以内で入力してください。空欄で保存すると消去されます。",
            "僅自己可見，最多 4096 字。留空儲存即可清除。",
        );
        let save = l.text("保存备注", "Save note", "メモを保存", "儲存備註");
        let edit_path = l.path("/account/favorites/edit");
        let content=view!{
            <section class="manager members reading-history favorite-posts">
                <a class="back" href=l.path("/account")>{users::account(l)}</a>
                <h1>{title(l)}<small>{list.total}</small></h1>
                <div inner_html=controls></div>
                {list.items.is_empty().then(||view!{<p class="sheet">{empty}</p>})}
                <ul>
                    {list.items.iter().map(|row|{
                        let day=row.created_at.get(..10).unwrap_or(&row.created_at);
                        let stamp = confirm(row);
                        let note = row.note.as_deref().unwrap_or_default();
                        let fields = |action: &'static str| view!{
                            <input type="hidden" name="filter" value=filter.to_string()/>
                            <input type="hidden" name="favorite_id" value=row.id.to_string()/>
                            <input type="hidden" name="confirm" value=stamp.clone()/>
                            <input type="hidden" name="page" value=page.to_string()/>
                            <input type="hidden" name="action" value=action/>
                        };
                        view!{
                            <li>
                                <div class="directory-name">
                                    <a href=l.path(&article_path(&row.slug))><bdi>{row.title.as_str()}</bdi></a>
                                    <div class="meta">
                                        <span>{saved}" "<time datetime=day>{day}</time></span>
                                        {row.category.as_ref().map(|t|view!{<span>{l.term_name(t)}</span>})}
                                    </div>
                                    {(!note.is_empty()).then(||view!{
                                        <p class="favorite-note"><bdi>{note}</bdi></p>
                                    })}
                                    {(!folders.is_empty()).then(||view!{
                                        <form method="post" action=edit_path.as_str() class="folder-move">
                                            {fields("move")}
                                            <select name="folder_id" aria-label=format!("{move_to} · {}",row.title)>
                                                <option value="0" selected=row.folder_id.is_none()>{unfiled}</option>
                                                {folders.iter().map(|d|view!{
                                                    <option value=d.id.to_string() selected=row.folder_id.is_some_and(|id|id==d.id)>{d.name.as_str()}</option>
                                                }).collect_view()}
                                            </select>
                                            <button type="submit" class="secondary">{apply}</button>
                                        </form>
                                    })}
                                    <details class="note-editor">
                                        <summary>{if note.is_empty() {add_note} else {edit_note}}</summary>
                                        <form method="post" action=edit_path.as_str()>
                                            {fields("note")}
                                            <label>{label}
                                                <textarea name="note" rows="3" dir="auto"
                                                    aria-describedby=format!("hint-{}",row.id)>{textarea_value(note)}</textarea>
                                            </label>
                                            <small id=format!("hint-{}",row.id)>{hint}</small>
                                            <button type="submit" class="primary">{save}</button>
                                        </form>
                                    </details>
                                </div>
                                <form method="post" action=edit_path.as_str()>
                                    {fields("remove")}
                                    <button class="secondary" aria-label=format!("{} · {}",remove(l),row.title)>{remove(l)}</button>
                                </form>
                            </li>
                        }
                    }).collect_view()}
                </ul>
                <div inner_html=pagination(l,&path,page,i64::from(page)<list.total_pages)></div>
            </section>
        }.to_html();
        self.document(&list_path(&path, page), title(l), Scope::Admin, content)
    }
}
