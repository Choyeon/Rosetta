use super::*;
use rosetta_database::{
    search_placeholders::{LANGS, localized},
    sponsors::Donate,
};

impl Page<'_> {
    pub fn sponsors(self, data: &Donate) -> String {
        let l = self.lang;
        let key = LANGS[l as usize];
        let title = localized(&data.title, key);
        let heading = if title.is_empty() {
            l.text("支持本站", "Support this site", "サイトを応援", "支持本站")
        } else {
            title
        };
        let methods=data.methods.iter().map(|m|view!{
            <section><h2>{localized(&m.name,key)}</h2><p>{localized(&m.note,key)}</p></section>
        }).collect_view();
        let donors=data.sponsors.iter().map(|d|view!{
            <li class="row"><strong>{d.name.as_str()}</strong><span>{d.amount.as_str()}</span><span>{d.date.as_str()}</span></li>
        }).collect_view();
        let html=view!{
            <article class="sheet">
                <h1>{heading}</h1>
                <p>{localized(&data.description,key)}</p>
                {methods}
                {data.methods.is_empty().then(||view!{<p>{l.text("目前没有可用的赞助方式。","No ways to contribute are available yet.","現在、支援方法はありません。","目前沒有可用的贊助方式。")}</p>})}
                {(!data.sponsors.is_empty()).then(||view!{
                    <section><h2>{l.text("感谢赞助","Supporters","支援者の皆さま","感謝贊助")}</h2><ul>{donors}</ul></section>
                })}
            </article>
        }.to_html();
        self.document("/sponsor", heading, Scope::Public, html)
    }
}
