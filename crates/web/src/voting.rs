use super::*;
use crate::activities::{deletion, pager};
use rosetta_database::voting::Poll;

pub const PATH: &str = "/admin/interaction/polls";

#[derive(Clone, Copy, Default)]
pub struct Filter {
    pub active: Option<bool>,
    pub post: Option<i64>,
}
impl Filter {
    pub fn url(self, l: Lang, page: i64) -> String {
        let mut path = l.path(PATH);
        let mut query = Vec::new();
        if let Some(active) = self.active {
            query.push(format!("is_active={active}"))
        }
        if let Some(post) = self.post {
            query.push(format!("post_id={post}"))
        }
        if page > 1 {
            query.push(format!("page={page}"))
        }
        if !query.is_empty() {
            path.push('?');
            path.push_str(&query.join("&"))
        }
        path
    }
}

fn editor(l: Lang, row: Option<&Poll>) -> impl IntoView + use<'_> {
    view! {
        <form method="post" class="sheet">
            {row.map(|p|view!{<input type="hidden" name="id" value=p.id/>})}
            <label>{l.text("标题","Title","タイトル","標題")}
                <input name="title" required maxlength="200" value=row.map(|p|p.title.as_str())/>
            </label>
            <label>{l.text("说明","Description","説明","說明")}
                <textarea name="description" maxlength="500" rows="3">{textarea_value(row.and_then(|p|p.description.as_deref()).unwrap_or(""))}</textarea>
            </label>
            <label>{l.text("文章编号，留空适用于全站","Post ID, blank for site-wide","記事 ID（空欄でサイト全体）","文章編號，留空適用於全站")}
                <input type="number" min="1" name="post_id" value=row.and_then(|p|p.post_id)/>
            </label>
            {row.is_none().then(||view!{
                <label>{l.text("选项，每行一项，共 2 至 20 项。保存后不可更换。","Enter 2–20 choices, one per line. Choices are fixed after saving.","選択肢は1行に1件、2～20件。保存後は変更できません。","選項，每行一項，共 2 至 20 項。儲存後不可更換。")}
                    <textarea name="choices" rows="5" required></textarea>
                </label>
            })}
            <label><input type="checkbox" name="is_active" checked=row.is_none_or(|p|p.is_active)/>{l.text("接受投票","Accept votes","投票受付中","接受投票")}</label>
            <label><input type="checkbox" name="allow_multiple" checked=row.is_some_and(|p|p.allow_multiple)/>{l.text("允许多选","Allow multiple choices","複数選択可","允許多選")}</label>
            <label><input type="checkbox" name="show_results" checked=row.is_none_or(|p|p.show_results)/>{l.text("公开结果","Show results publicly","結果を公開","公開結果")}</label>
            <button name="action" value="save">{l.text("保存","Save","保存","儲存")}</button>
        </form>
    }
}

impl Page<'_> {
    pub fn poll_manager(
        self,
        rows: &[Poll],
        filter: Filter,
        page: i64,
        pages: i64,
        error: Option<&str>,
    ) -> String {
        let l = self.lang;
        let heading = l.text("投票管理", "Polls", "投票管理", "投票管理");
        let html=view!{
            <section class="manager">
                <h1>{heading}</h1>
                {error.map(|e|view!{<p role="alert" class="error">{e}</p>})}
                <details class="note-editor" open=rows.is_empty()><summary>{l.text("新建投票","Create poll","投票を作成","新增投票")}</summary>{editor(l,None)}</details>
                <nav>{[None,Some(true),Some(false)].into_iter().map(|active|{
                    let url=Filter{active,..filter}.url(l,1);
                    view!{<a href=url aria-current=(filter.active==active).then_some("page")>{match active{
                        None=>l.text("全部","All","すべて","全部"),
                        Some(true)=>l.text("进行中","Open","受付中","進行中"),
                        Some(false)=>l.text("已结束","Closed","終了","已結束"),
                    }}</a>}
                }).collect_view()}</nav>
                {rows.is_empty().then(||view!{<p>{l.text("暂无投票","No polls yet","投票はありません","暫無投票")}</p>})}
                <ul>{rows.iter().map(|p|view!{
                    <li>
                        <h2>{p.title.as_str()}</h2>
                        <small>{p.post_id.map_or_else(||l.text("全站","Site-wide","サイト全体","全站").to_owned(),|id|format!("{} #{id}",l.text("文章","Post","記事","文章")))}
                            " · "{if p.show_results{l.text("结果公开","Public results","結果を公開","結果公開")}else{l.text("结果仅管理员可见","Staff-only results","管理者のみ閲覧可","結果僅管理員可見")}}
                            " · "{l.text("总票数","Votes","総票数","總票數")}" "{p.total_votes}
                        </small>
                        <ol>{p.choices.iter().map(|c|{
                            let votes=c.votes_count.unwrap_or_default();
                            let percent=100.0 * votes as f64 / p.total_votes.max(1) as f64;
                            view!{<li>{c.text.as_str()}" · "{votes}" "{format!("({percent:.1}%)")}<progress value=votes max=p.total_votes.max(1)></progress></li>}
                        }).collect_view()}</ol>
                        <details class="note-editor"><summary>{l.text("编辑","Edit","編集","編輯")}</summary>{editor(l,Some(p))}</details>
                        <div class="row-actions">
                            <form method="post" action=filter.url(l,page)>
                                <input type="hidden" name="id" value=p.id/>
                                <button name="action" value=if p.is_active{"close"}else{"open"}>{if p.is_active{l.text("结束","Close poll","終了","結束")}else{l.text("重新开启","Reopen","再開","重新開啟")}}</button>
                            </form>
                            {deletion(l,p.id)}
                        </div>
                    </li>
                }).collect_view()}</ul>
                {pager(l,page,pages,|p|filter.url(l,p))}
            </section>
        }.to_html();
        self.document(PATH, heading, Scope::Admin, html)
    }
}
