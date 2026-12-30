use super::*;
use rosetta_database::HotList;

pub(super) fn title(l: Lang) -> &'static str {
    l.text("热门文章", "Trending posts", "人気記事", "熱門文章")
}

impl Page<'_> {
    pub fn hot(self, list: &HotList, rank: Option<&str>) -> String {
        let l = self.lang;
        let heading = title(l);
        let about = if rank.is_some() {
            l.text(
            "各周期共用累计热度。每次浏览计 1 分，每个赞计 5 分，每条公开评论计 3 分。同分时新文章在前。",
            "All periods use lifetime scores. Each view adds 1 point, each like 5 and each public comment 3. Newer posts win ties.",
            "すべての期間で累計スコアを使います。閲覧は1点、いいねは5点、公開コメントは3点。同点なら新しい記事が先です。",
            "各週期共用累計熱度。每次瀏覽計 1 分，每個讚計 5 分，每則公開評論計 3 分。同分時新文章在前。"
        )
        } else {
            l.text(
            "优先展示近 30 天发布的文章，按浏览次数、点赞数、公开评论数和发布时间加权排序。名额有余时补入更早的文章。",
            "Posts from the last 30 days come first. Views, likes and public comments carry more weight on newer posts. Older posts fill any remaining places.",
            "過去30日間に公開された記事を優先し、閲覧数、いいね数、公開コメント数と新しさで順位を決めます。空きがあれば以前の記事も掲載します。",
            "優先顯示近 30 天發佈的文章，依瀏覽次數、按讚數、公開評論數和發佈時間加權排序。名額有餘時補入更早的文章。",
        )
        };
        let periods = [
            (None, l.text("综合", "Trending", "総合", "綜合")),
            (Some("day"), l.text("日榜", "Day", "日間", "日榜")),
            (Some("week"), l.text("周榜", "Week", "週間", "週榜")),
            (Some("month"), l.text("月榜", "Month", "月間", "月榜")),
            (Some("all"), l.text("总榜", "All time", "累計", "總榜")),
        ];
        let path = |p: Option<&str>| {
            p.map_or_else(
                || "/posts/hot".to_owned(),
                |p| format!("/posts/hot?rank={p}"),
            )
        };
        let original = l.text(
            "打开原地址为 hot 的文章",
            "Read the original post at “hot”",
            "旧アドレス「hot」の記事を読む",
            "開啟原網址為 hot 的文章",
        );
        let empty = l.text(
            "还没有发布文章。",
            "No posts yet.",
            "まだ記事はありません。",
            "還沒有發佈文章。",
        );
        let rows = list.posts.iter().enumerate().map(|(i,p)| {
            let date = p.published_at.get(..10).unwrap_or(&p.published_at);
            let views = match l {
                Lang::Zh => format!("{} 次浏览",p.views),
                Lang::En if p.views == 1 => "1 view".into(),
                Lang::En => format!("{} views",p.views),
                Lang::Ja => format!("{} 回閲覧",p.views),
                Lang::Hant => format!("{} 次瀏覽",p.views),
            };
            let count=p.comments_count;
            let comments=match l{
                Lang::En if count==1=>"1 comment".to_owned(),
                Lang::En=>format!("{count} comments"),
                Lang::Ja=>format!("コメント {count} 件"),
                Lang::Zh=>format!("{count} 条评论"),
                Lang::Hant=>format!("{count} 則評論"),
            };
            let points=rank.map(|_|format!(" · {} {}",p.score(),l.text("分","pts","点","分")));
            view! {
                <li>
                    <span class="place" aria-hidden="true">{format!("{:02}",i+1)}</span>
                    <div>
                        <h2><a href=l.path(&article_path(&p.slug))><bdi>{p.title.as_str()}</bdi></a></h2>
                        <div class="meta"><time datetime=date>{date}</time>" · "{views}" · "{likes::count(l,p.likes_count)}" · "{comments}{points}</div>
                        <p>{public::summary(&p.excerpt)}</p>
                    </div>
                </li>
            }
        }).collect_view();
        let content = view! {
            <section class="index">
                <h1>{heading}</h1>
                <div inner_html=public::sections(l,"/posts/hot",None)></div>
                <nav class="folder-filters" aria-label=l.text("榜单","Rankings","ランキング","排行榜")>
                    {periods.into_iter().map(|(p,name)|view!{
                        <a href=l.path(&path(p)) aria-current=(rank==p).then_some("page")>{name}</a>
                    }).collect_view()}
                </nav>
                <p>{about}</p>
                {list.has_hot_slug.then(||view!{<p><a href=l.path(HOT_ARTICLE)>{original}" →"</a></p>})}
                {list.posts.is_empty().then(||view!{<p class="muted">{empty}</p>})}
                <ol class="hot-list" role="list">{rows}</ol>
            </section>
        }.to_html();
        self.document_with_links(
            "/posts/hot",
            heading,
            Scope::Public,
            content,
            None,
            &path(rank),
        )
    }
}
