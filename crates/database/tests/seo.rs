#[path = "support/seo.rs"]
mod seo;

#[tokio::test]
async fn seo_scores_rank_published_posts_before_pagination() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("seo.db").display());
    seo::scores(&url).await
}
