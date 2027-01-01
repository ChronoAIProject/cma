//! MongoDB handles and operations used by the reporting persistence.
use crate::sandbox_metrics::{cursor::CursorSigner, MetricsError, Result};
use crate::{
    report_store_startup_rules::{report_bulk_update_allowed, report_bulk_update_applied},
    transaction_scope as tx, unavailable,
};
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession, Collection, Database,
};
use std::{sync::Arc, time::Duration};

#[derive(Clone)]
pub struct ReportingStore {
    pub client: Client,
    pub db: Database,
    pub signer: Arc<CursorSigner>,
    pub(crate) transaction_policy: tx::Policy,
}

impl ReportingStore {
    pub fn new(client: Client, db: Database, key: &[u8], transaction_policy: tx::Policy) -> Self {
        Self {
            client,
            db,
            signer: Arc::new(CursorSigner::new(key)),
            transaction_policy,
        }
    }

    pub fn with_client(&self, client: Client) -> Self {
        let db = client.database(self.db.name());
        Self {
            client,
            db,
            signer: Arc::clone(&self.signer),
            transaction_policy: self.transaction_policy,
        }
    }

    pub fn collection(&self, name: &str) -> Collection<Document> {
        self.db.collection(name)
    }

    pub async fn snapshot(&self) -> Result<ClientSession> {
        self.client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)
    }

    // formal: core — Apply the original bulk limit and check the actual MongoDB reply through the proved rule. | report_store_startup_rules::report_bulk_update_applied
    pub async fn bulk_updates_with_deadline(
        &self,
        collection: &str,
        updates: Vec<Document>,
        session: Option<&mut mongodb::ClientSession>,
        deadline: Duration,
    ) -> tx::Result<()> {
        if !report_bulk_update_allowed(updates.len()) {
            return Err(MetricsError::Busy.into());
        }
        let command = self.db.run_command(
            doc! {"update":collection,"updates":updates,"ordered":false,"maxTimeMS":deadline.as_millis() as i64},
        );
        let result = match session {
            Some(session) => command.session(session).await,
            None => command.await,
        }
        .map_err(tx::mongo)?;
        if !bulk_reply_applied(&result) {
            return Err(tx::ErrorKind::Command(result));
        }
        Ok(())
    }
}

// formal: core — Project the actual MongoDB array length and presence of the write-concern field. | report_store_startup_rules::report_bulk_update_applied
fn bulk_reply_applied(reply: &Document) -> bool {
    let write_errors = reply.get_array("writeErrors").ok().map(Vec::len);
    report_bulk_update_applied(write_errors, reply.contains_key("writeConcernError"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::Bson;

    #[test]
    fn bulk_reply_uses_exact_mongodb_field_shapes() {
        assert!(bulk_reply_applied(&doc! {}));
        assert!(bulk_reply_applied(&doc! {"writeErrors": Bson::Array(vec![])}));
        assert!(bulk_reply_applied(&doc! {"writeErrors": {"code": 9}}));
        assert!(!bulk_reply_applied(&doc! {"writeErrors": [{"code": 9}]}));
        assert!(!bulk_reply_applied(&doc! {"writeConcernError": Bson::Null}));
        assert!(!bulk_reply_applied(&doc! {
            "writeErrors": [],
            "writeConcernError": {"code": 64},
        }));
    }
}
