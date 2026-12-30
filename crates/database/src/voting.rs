//! Ballots are unique per signed-in voter. Totals count selections, not ballots.
use super::*;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Poll {
    pub id: i64,
    pub title: String,
    pub description: Option<String>,
    pub post_id: Option<i64>,
    pub is_active: bool,
    pub allow_multiple: bool,
    pub show_results: bool,
    pub created_at: String,
    #[sqlx(skip)]
    pub choices: Vec<Choice>,
    #[sqlx(skip)]
    pub total_votes: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Choice {
    #[sqlx(rename = "choice_id")]
    pub id: i64,
    #[sqlx(rename = "label")]
    pub text: String,
    #[sqlx(rename = "position")]
    pub order: i64,
    pub votes_count: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct Row {
    #[sqlx(flatten)]
    poll: Poll,
    #[sqlx(flatten)]
    choice: Choice,
}

#[derive(Default)]
pub struct Patch {
    pub title: Option<String>,
    pub description: Option<Option<String>>,
    pub post_id: Option<Option<i64>>,
    pub is_active: Option<bool>,
    pub allow_multiple: Option<bool>,
    pub show_results: Option<bool>,
}

pub enum Change<'a> {
    Create(&'a [String], &'a str),
    Update(i64),
}

#[derive(Debug, PartialEq)]
pub enum Saved {
    Id(i64),
    MissingPost,
    Missing,
}

#[derive(Debug, PartialEq)]
pub enum Vote {
    Recorded,
    Missing,
    Ended,
    Duplicate,
    SingleOnly,
    BadChoice,
}

impl Database {
    pub async fn polls(
        &self,
        active: Option<bool>,
        post: Option<i64>,
        staff: bool,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Poll>, i64)> {
        let total = with_pool!(self, |pool| {
            sqlx::query_scalar("SELECT count(*) FROM polls WHERE (is_active=$1 OR $1 IS NULL) AND (post_id=$2 OR $2 IS NULL)")
                .bind(active).bind(post).fetch_one(pool).await?
        });
        Ok((
            self.poll_rows(active, post, None, staff, limit, offset)
                .await?,
            total,
        ))
    }

    pub async fn poll(&self, id: i64, staff: bool) -> Result<Option<Poll>> {
        Ok(self
            .poll_rows(None, None, Some(id), staff, 1, 0)
            .await?
            .pop())
    }

    async fn poll_rows(
        &self,
        active: Option<bool>,
        post: Option<i64>,
        id: Option<i64>,
        staff: bool,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Poll>> {
        // Limit polls before joining choices. Count every visible choice from the
        // same statement snapshot, then sum only those counts for the total.
        let sql="WITH selected AS (
            SELECT * FROM polls WHERE (is_active=$1 OR $1 IS NULL) AND (post_id=$2 OR $2 IS NULL)
            AND (id=$3 OR $3 IS NULL) ORDER BY created_at DESC,id DESC LIMIT $4 OFFSET $5)
            SELECT p.*,c.id AS choice_id,c.label,c.position,
              CASE WHEN p.show_results OR $6 THEN (SELECT count(*) FROM poll_votes v WHERE v.choice_id=c.id) END AS votes_count
            FROM selected p JOIN poll_choices c ON c.poll_id=p.id
            ORDER BY p.created_at DESC,p.id DESC,c.position";
        let rows = with_pool!(self, |pool| {
            sqlx::query_as::<_, Row>(sql)
                .bind(active)
                .bind(post)
                .bind(id)
                .bind(limit)
                .bind(offset)
                .bind(staff)
                .fetch_all(pool)
                .await?
        });
        let mut polls = Vec::<Poll>::new();
        for Row { poll, choice } in rows {
            if polls.last().is_none_or(|last| last.id != poll.id) {
                polls.push(poll)
            }
            if let Some(entry) = polls.last_mut() {
                entry.total_votes += choice.votes_count.unwrap_or_default();
                entry.choices.push(choice);
            }
        }
        Ok(polls)
    }

    pub async fn save_poll(&self, change: Change<'_>, patch: &Patch) -> Result<Saved> {
        let mut writer = self.interaction_writer().await?;
        let id = with_tx!(writer, |tx| {
            if let Some(Some(post_id)) = patch.post_id {
                let sql = match self.0 {
                    Backend::Sqlite(_) => "SELECT id FROM posts WHERE id=$1",
                    Backend::Postgres(_) => "SELECT id FROM posts WHERE id=$1 FOR KEY SHARE",
                };
                if sqlx::query(sql)
                    .bind(post_id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .is_none()
                {
                    return Ok(Saved::MissingPost);
                }
            }
            match change {
                Change::Create(choices, now) => {
                    ensure!(
                        (2..=20).contains(&choices.len()),
                        "invalid number of choices"
                    );
                    let id:i64=sqlx::query_scalar("INSERT INTO polls(title,description,post_id,is_active,allow_multiple,show_results,created_at)
                        VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id")
                        .bind(&patch.title).bind(patch.description.as_ref().and_then(Option::as_deref)).bind(patch.post_id.flatten())
                        .bind(patch.is_active.unwrap_or(true)).bind(patch.allow_multiple.unwrap_or(false))
                        .bind(patch.show_results.unwrap_or(true)).bind(now).fetch_one(&mut *tx).await?;
                    for (pos, text) in choices.iter().enumerate() {
                        sqlx::query(
                            "INSERT INTO poll_choices(poll_id,label,position) VALUES($1,$2,$3)",
                        )
                        .bind(id)
                        .bind(text)
                        .bind(pos as i64)
                        .execute(&mut *tx)
                        .await?;
                    }
                    id
                }
                Change::Update(id) => {
                    let changed = sqlx::query(
                        "UPDATE polls SET title=COALESCE($1,title),
                        description=CASE WHEN $2 THEN $3 ELSE description END,
                        post_id=CASE WHEN $4 THEN $5 ELSE post_id END,
                        is_active=COALESCE($6,is_active),allow_multiple=COALESCE($7,allow_multiple),
                        show_results=COALESCE($8,show_results) WHERE id=$9",
                    )
                    .bind(&patch.title)
                    .bind(patch.description.is_some())
                    .bind(patch.description.as_ref().and_then(Option::as_deref))
                    .bind(patch.post_id.is_some())
                    .bind(patch.post_id.flatten())
                    .bind(patch.is_active)
                    .bind(patch.allow_multiple)
                    .bind(patch.show_results)
                    .bind(id)
                    .execute(tx)
                    .await?;
                    if changed.rows_affected() == 0 {
                        return Ok(Saved::Missing);
                    }
                    id
                }
            }
        });
        writer.commit().await?;
        Ok(Saved::Id(id))
    }

    pub async fn cast_vote(&self, poll: i64, user: Option<i64>, ids: &[i64]) -> Result<Vote> {
        let mut writer = self.interaction_writer().await?;
        // A closing edit must serialize with the active check and the whole ballot.
        let sql = match self.0 {
            Backend::Sqlite(_) => "SELECT is_active,allow_multiple FROM polls WHERE id=$1",
            Backend::Postgres(_) => {
                "SELECT is_active,allow_multiple FROM polls WHERE id=$1 FOR SHARE"
            }
        };
        with_tx!(writer, |tx| {
            let Some((active, multi)) = sqlx::query_as::<_, (bool, bool)>(sql)
                .bind(poll)
                .fetch_optional(&mut *tx)
                .await?
            else {
                return Ok(Vote::Missing);
            };
            if !active {
                return Ok(Vote::Ended);
            }
            let Some(ballot) = sqlx::query_scalar::<_, i64>(
                "INSERT INTO poll_ballots(poll_id,user_id) VALUES($1,$2)
                ON CONFLICT(poll_id,user_id) DO NOTHING RETURNING id",
            )
            .bind(poll)
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?
            else {
                return Ok(Vote::Duplicate);
            };
            if !multi && ids.len() > 1 {
                return Ok(Vote::SingleOnly);
            }
            if !(1..=20).contains(&ids.len()) {
                return Ok(Vote::BadChoice);
            }
            for id in ids {
                let saved = sqlx::query(
                    "INSERT INTO poll_votes(ballot_id,choice_id)
                    SELECT $1,id FROM poll_choices WHERE poll_id=$2 AND id=$3
                    ON CONFLICT(ballot_id,choice_id) DO NOTHING",
                )
                .bind(ballot)
                .bind(poll)
                .bind(id)
                .execute(&mut *tx)
                .await?;
                if saved.rows_affected() != 1 {
                    return Ok(Vote::BadChoice);
                }
            }
        });
        writer.commit().await?;
        Ok(Vote::Recorded)
    }

    pub async fn delete_poll(&self, id: i64) -> Result<bool> {
        with_pool!(self, |pool| {
            Ok(sqlx::query("DELETE FROM polls WHERE id=$1")
                .bind(id)
                .execute(pool)
                .await?
                .rows_affected()
                == 1)
        })
    }
}
