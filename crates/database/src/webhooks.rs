//! Synthetic endpoints. A digest tracks rotation without keeping a usable signing key.
use super::*;

#[derive(Serialize, sqlx::FromRow)]
pub struct Endpoint {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub provider: String,
    #[sqlx(try_from = "String")]
    pub events: Events,
    pub active: bool,
    pub has_secret: bool,
    pub last_triggered_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct Events(pub Vec<String>);

impl From<String> for Events {
    fn from(value: String) -> Self {
        Self(serde_json::from_str(&value).unwrap_or_default())
    }
}

#[derive(Default)]
pub struct Changes {
    pub name: Option<String>,
    pub url: Option<String>,
    pub events: Option<Vec<String>>,
    pub provider: Option<String>,
    pub active: Option<bool>,
    /// None keeps the existing value. Some("") clears it.
    pub secret_digest: Option<String>,
}

pub enum Save {
    Create { actor: i64 },
    Update(i64),
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Delivery {
    pub id: i64,
    pub event_type: String,
    pub status_code: Option<i64>,
    pub error: Option<String>,
    pub response_body: Option<String>,
    pub delivered_at: String,
    pub created_at: String,
}

pub enum Dispatch {
    New {
        endpoint: i64,
        event: String,
        payload: String,
    },
    Retry(i64),
}

pub struct Receipt {
    pub status_code: Option<i64>,
    pub error: Option<&'static str>,
    pub response_body: Option<&'static str>,
}

pub enum Attempt {
    Missing,
    Skipped,
    Recorded { endpoint: i64, receipt: Receipt },
}

const READ: &str = "SELECT e.id,e.name,e.url,e.provider,e.events,e.active,
    (e.secret_digest IS NOT NULL) AS has_secret,e.created_at,e.updated_at,
    (SELECT MAX(delivered_at) FROM webhook_deliveries WHERE endpoint_id=e.id) AS last_triggered_at
    FROM webhook_endpoints e";

impl Database {
    pub async fn webhooks(&self, limit: i64, offset: i64) -> Result<(Vec<Endpoint>, i64)> {
        let list = format!("{READ} ORDER BY e.created_at DESC,e.id DESC LIMIT $1 OFFSET $2");
        with_pool!(self, |pool| {
            let total = sqlx::query_scalar("SELECT COUNT(*) FROM webhook_endpoints")
                .fetch_one(pool)
                .await?;
            let items = sqlx::query_as(&list)
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await?;
            Ok((items, total))
        })
    }

    pub async fn webhook(&self, id: i64) -> Result<Option<Endpoint>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&format!("{READ} WHERE e.id=$1"))
                .bind(id)
                .fetch_optional(pool)
                .await?)
        })
    }

    pub async fn save_webhook(
        &self,
        op: Save,
        changes: Changes,
        now: &str,
    ) -> Result<Option<Endpoint>> {
        let mut writer = self.interaction_writer().await?;
        let events = changes
            .events
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let row = with_tx!(writer, |tx| {
            let id:Option<i64> = match op {
                Save::Create { actor } => sqlx::query_scalar("INSERT INTO webhook_endpoints
                    (name,url,provider,events,active,secret_digest,created_by_id,created_at,updated_at)
                    VALUES ($1,$2,$3,$4,$5,NULLIF($6,''),$7,$8,$8) RETURNING id")
                    .bind(changes.name).bind(changes.url).bind(changes.provider.as_deref().unwrap_or("generic"))
                    .bind(events).bind(changes.active.unwrap_or(true)).bind(changes.secret_digest)
                    .bind(actor).bind(now).fetch_optional(&mut *tx).await?,
                Save::Update(id) => sqlx::query_scalar("UPDATE webhook_endpoints SET
                    name=COALESCE($1,name),url=COALESCE($2,url),provider=COALESCE($3,provider),
                    events=COALESCE($4,events),active=COALESCE($5,active),
                    secret_digest=NULLIF(COALESCE($6,secret_digest),''),updated_at=$7
                    WHERE id=$8 RETURNING id")
                    .bind(changes.name).bind(changes.url).bind(changes.provider)
                    .bind(events).bind(changes.active).bind(changes.secret_digest).bind(now).bind(id)
                    .fetch_optional(&mut *tx).await?,
            };
            let Some(id) = id else { return Ok(None) };
            sqlx::query_as(&format!("{READ} WHERE e.id=$1"))
                .bind(id)
                .fetch_one(tx)
                .await?
        });
        writer.commit().await?;
        Ok(Some(row))
    }

    pub async fn delete_webhook(&self, id: i64) -> Result<bool> {
        with_pool!(self, |pool| {
            Ok(sqlx::query("DELETE FROM webhook_endpoints WHERE id=$1")
                .bind(id)
                .execute(pool)
                .await?
                .rows_affected()
                == 1)
        })
    }

    pub async fn webhook_deliveries(
        &self,
        id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<Option<(Vec<Delivery>, i64)>> {
        with_pool!(self, |pool| {
            let Some(total) = sqlx::query_scalar(
                "SELECT (SELECT COUNT(*) FROM webhook_deliveries
                WHERE endpoint_id=e.id) FROM webhook_endpoints e WHERE id=$1",
            )
            .bind(id)
            .fetch_optional(pool)
            .await?
            else {
                return Ok(None);
            };
            let items=sqlx::query_as("SELECT id,event_type,status_code,error,response_body,delivered_at,created_at
                FROM webhook_deliveries WHERE endpoint_id=$1 ORDER BY created_at DESC,id DESC LIMIT $2 OFFSET $3")
                .bind(id).bind(limit).bind(offset).fetch_all(pool).await?;
            Ok(Some((items, total)))
        })
    }

    /// Keep the destination stable through the synchronous, in-memory simulation.
    /// Manual tests/retries bypass subscription filtering, as in the legacy API.
    pub async fn simulate_webhook(
        &self,
        op: Dispatch,
        now: &str,
        send: impl FnOnce(&Endpoint, &str, &[u8]) -> Receipt + Send,
    ) -> Result<Attempt> {
        let mut writer = self.interaction_writer().await?;
        let lock = if matches!(self.0, Backend::Postgres(_)) {
            " FOR UPDATE OF e"
        } else {
            ""
        };
        let attempt = with_tx!(writer, |tx| {
            let (id, event, payload, retry) = match op {
                Dispatch::New {
                    endpoint,
                    event,
                    payload,
                } => (endpoint, event, payload, None),
                Dispatch::Retry(key) => {
                    let row: Option<(i64, String, String)> = sqlx::query_as(
                        "SELECT endpoint_id,event_type,payload
                        FROM webhook_deliveries WHERE id=$1",
                    )
                    .bind(key)
                    .fetch_optional(&mut *tx)
                    .await?;
                    let Some((id, event, payload)) = row else {
                        return Ok(Attempt::Missing);
                    };
                    (id, event, payload, Some(key))
                }
            };
            let Some(endpoint) =
                sqlx::query_as::<_, Endpoint>(&format!("{READ} WHERE e.id=$1{lock}"))
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?
            else {
                return Ok(Attempt::Missing);
            };
            if retry.is_none()
                && event != "test"
                && (!endpoint.active || !endpoint.events.0.contains(&event))
            {
                return Ok(Attempt::Skipped);
            }
            let receipt = send(&endpoint, &event, payload.as_bytes());
            if let Some(key) = retry {
                sqlx::query(
                    "UPDATE webhook_deliveries SET status_code=$1,error=$2,response_body=$3,
                    delivered_at=$4 WHERE id=$5",
                )
                .bind(receipt.status_code)
                .bind(receipt.error)
                .bind(receipt.response_body)
                .bind(now)
                .bind(key)
                .execute(tx)
                .await?;
            } else {
                sqlx::query("INSERT INTO webhook_deliveries
                    (endpoint_id,event_type,payload,status_code,error,response_body,delivered_at,created_at)
                    VALUES ($1,$2,$3,$4,$5,$6,$7,$7)")
                    .bind(id).bind(event).bind(payload).bind(receipt.status_code)
                    .bind(receipt.error).bind(receipt.response_body).bind(now).execute(tx).await?;
            }
            Attempt::Recorded {
                endpoint: id,
                receipt,
            }
        });
        writer.commit().await?;
        Ok(attempt)
    }
}
