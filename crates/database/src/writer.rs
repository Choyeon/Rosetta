//! Both single actions and batches run the same SQL. Only the outer caller
//! commits. Dropping a writer on an error or a stale version rolls back all rows.
use super::{Backend, Database, ReadingTarget, User, adjacent};
use anyhow::Result;
use sqlx::{Postgres, Sqlite, Transaction};

enum Tx {
    Lite(Transaction<'static, Sqlite>),
    Pg(Transaction<'static, Postgres>),
}
pub(super) struct Writer<'a> {
    pub(super) db: &'a Database,
    tx: Tx,
}

impl Database {
    pub(super) async fn interaction_writer(&self) -> Result<Writer<'_>> {
        let tx = match &self.0 {
            Backend::Sqlite(pool) => Tx::Lite(pool.begin_with("BEGIN IMMEDIATE").await?),
            Backend::Postgres(pool) => Tx::Pg(
                pool.begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
                    .await?,
            ),
        };
        Ok(Writer { db: self, tx })
    }

    /// Take the publication lock before looking up either a like or a favorite.
    /// A recycler must not move the row between that lookup and the write.
    pub(super) async fn lock_interaction(
        &self,
        reader: &User,
        target: ReadingTarget<'_>,
    ) -> Result<Option<(Writer<'_>, i64)>> {
        let mut writer = self.interaction_writer().await?;
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR UPDATE OF b FOR SHARE OF u",
        };
        let sql = format!(
            "SELECT b.id {} CROSS JOIN users u
             WHERE u.id=$1 AND u.session_version=$2 AND u.is_active AND NOT u.is_banned
               AND (CAST($3 AS BIGINT) IS NULL OR b.generation=$3)
               AND {} AND {} {lock}",
            self.article_source(),
            target.anchor(),
            adjacent::VISIBLE
        );
        let id = with_tx!(writer, |tx| {
            let query = sqlx::query_scalar::<_, i64>(&sql)
                .bind(reader.id)
                .bind(reader.session_version);
            let query = match target {
                ReadingTarget::Id(id) => query.bind(None::<i64>).bind(id),
                ReadingTarget::Slug(slug, generation) => query.bind(generation).bind(slug),
            };
            query.fetch_optional(tx).await?
        });
        Ok(id.map(|id| (writer, id)))
    }

    pub(super) async fn writer(&self) -> Result<Writer<'_>> {
        let tx = match &self.0 {
            Backend::Sqlite(pool) => Tx::Lite(pool.begin().await?),
            Backend::Postgres(pool) => Tx::Pg(pool.begin().await?),
        };
        Ok(Writer { db: self, tx })
    }
}

impl Writer<'_> {
    pub(super) async fn commit(self) -> Result<()> {
        match self.tx {
            Tx::Lite(tx) => tx.commit().await?,
            Tx::Pg(tx) => tx.commit().await?,
        }
        Ok(())
    }

    pub(super) fn connection(&mut self) -> Connection<'_> {
        match &mut self.tx {
            Tx::Lite(tx) => Connection::Lite(tx),
            Tx::Pg(tx) => Connection::Pg(tx),
        }
    }
}

pub(super) enum Connection<'a> {
    Lite(&'a mut sqlx::SqliteConnection),
    Pg(&'a mut sqlx::PgConnection),
}
