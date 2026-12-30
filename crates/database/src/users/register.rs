use super::*;

impl Database {
    /// Legacy usernames can look like another account's email address.
    /// Never choose a recovery recipient from an ambiguous match.
    pub async fn recovery_user(&self, account: &str) -> Result<Option<User>> {
        let sql = format!("SELECT {FIELDS} FROM users WHERE username=$1 OR email=$1 LIMIT 2");
        let mut users = with_pool!(self, |pool| {
            sqlx::query_as::<_, User>(&sql)
                .bind(account)
                .fetch_all(pool)
                .await?
        });
        Ok(if users.len() == 1 { users.pop() } else { None })
    }

    pub async fn registration_conflict(
        &self,
        username: &str,
        email: &str,
    ) -> Result<Option<ProfileConflict>> {
        let conflict: (bool, bool) = with_pool!(self, |pool| {
            sqlx::query_as("SELECT EXISTS(SELECT 1 FROM users WHERE username=$1), EXISTS(SELECT 1 FROM users WHERE email=$2)")
                .bind(username).bind(email).fetch_one(pool).await?
        });
        Ok(match conflict {
            (true, _) => Some(ProfileConflict::Username),
            (_, true) => Some(ProfileConflict::Email),
            _ => None,
        })
    }

    /// A duplicate must never leave a login without its intended email address.
    pub async fn register_subscriber(
        &self,
        username: &str,
        email: &str,
        nickname: &str,
        hash: &str,
    ) -> Result<Option<User>> {
        ensure!(
            !hash.is_empty() && !email.is_empty(),
            "invalid registration"
        );
        let mut writer = self.writer().await?;
        if let crate::writer::Connection::Pg(tx) = writer.connection() {
            // MAX(id)+1 must stay unique across independent service instances too.
            sqlx::query("LOCK TABLE users IN SHARE ROW EXCLUSIVE MODE")
                .execute(&mut *tx)
                .await?;
        }
        let sql = format!(
            "INSERT INTO users (id,username,email,nickname,password_hash,role,is_active,created_at)
             VALUES ((SELECT MAX(id)+1 FROM users),$1,$2,$3,$4,'subscriber',TRUE,{})
             ON CONFLICT DO NOTHING RETURNING {FIELDS}",
            self.joined_at_sql()
        );
        let user = with_tx!(writer, |tx| {
            sqlx::query_as::<_, User>(&sql)
                .bind(username)
                .bind(email)
                .bind(nickname)
                .bind(hash)
                .fetch_optional(&mut *tx)
                .await?
        });
        writer.commit().await?;
        Ok(user)
    }
}
