use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use time::OffsetDateTime;
use wpkeep_core::contracts::{HostKey, HostKeyStore, Result, ServerAddress};

use crate::{Database, values::time};

#[async_trait]
impl HostKeyStore for Database {
    async fn trusted_key(&self, server: &ServerAddress) -> Result<Option<HostKey>> {
        let server = server.clone();
        self.with(move |sql| {
            Ok(sql
                .query_row(
                    "SELECT algorithm, key, fingerprint FROM host_keys
                     WHERE host = ?1 AND port = ?2",
                    params![server.host(), server.port()],
                    |row| {
                        Ok(HostKey {
                            algorithm: row.get(0)?,
                            key: row.get(1)?,
                            fingerprint: row.get(2)?,
                        })
                    },
                )
                .optional()?)
        })
        .await
    }

    async fn trust_key(&self, server: &ServerAddress, key: &HostKey) -> Result<()> {
        let (server, key) = (server.clone(), key.clone());
        self.with(move |sql| {
            sql.execute(
                "INSERT OR REPLACE INTO host_keys
                     (host, port, algorithm, key, fingerprint, accepted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    server.host(),
                    server.port(),
                    key.algorithm,
                    key.key,
                    key.fingerprint,
                    time(OffsetDateTime::now_utc())?,
                ],
            )?;
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_is_kept_per_server_and_can_be_replaced() {
        let database = Database::in_memory().unwrap();
        let server = ServerAddress::new("example.com", 22).unwrap();
        let other_port = ServerAddress::new("example.com", 2222).unwrap();
        let key = |byte| HostKey {
            algorithm: "ssh-ed25519".to_owned(),
            key: vec![byte],
            fingerprint: format!("SHA256:{byte}"),
        };
        assert_eq!(database.trusted_key(&server).await.unwrap(), None);

        database.trust_key(&server, &key(1)).await.unwrap();
        database.trust_key(&other_port, &key(2)).await.unwrap();
        database.trust_key(&server, &key(3)).await.unwrap();
        assert_eq!(database.trusted_key(&server).await.unwrap(), Some(key(3)));
        assert_eq!(
            database.trusted_key(&other_port).await.unwrap(),
            Some(key(2))
        );
    }
}
