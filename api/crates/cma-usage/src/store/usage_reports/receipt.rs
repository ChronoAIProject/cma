use super::unavailable;
use crate::pool::DB_DEADLINE;
use crate::receipt_authority::{allocation_receipt_key, retained_receipt_owner, LiveReceiptOwner};
use crate::sandbox_metrics::{FrozenEvidenceReceipt, MetricsError, ReceiptQuery, Result, Scope};
use crate::ReportingStore;
use futures_util::future::BoxFuture;
use mongodb::{bson::doc, options::ReadConcern, ClientSession};

/// Retained Sandbox allocation state used by the Usage ledger.
pub const ALLOCATION_STATES: &str = "sandbox_usage";

/// Same-snapshot reads whose application owners supply the retained boundaries.
pub trait ReceiptSources: Sync {
    fn live_owner<'a>(
        &'a self,
        sandbox: &'a str,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<ReceiptLiveOwner>>;

    fn measured<'a>(
        &'a self,
        owner: &'a str,
        sandbox: &'a str,
        query: ReceiptQuery,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<FrozenEvidenceReceipt>>>;
}

pub enum ReceiptLiveOwner {
    Absent,
    Unreadable,
    Owner(String),
}

impl ReportingStore {
    // formal: blocked — Check the allocation key and the live owner before the measured read in the same session. | MongoDB driver | allocation_receipt_key and retained_receipt_owner decide. This function starts the timer only for enabled receipts and awaits both sources. | store::usage_reports::receipt::tests::disabled_receipt_skips_the_reporting_timer_and_sources
    pub async fn read_usage_receipt<T>(
        &self,
        scope: &Scope,
        sandbox: &str,
        query: ReceiptQuery,
        receipts_enabled: bool,
        begin_read: impl FnOnce() -> Result<T>,
        sources: &impl ReceiptSources,
    ) -> Result<Option<FrozenEvidenceReceipt>> {
        let key = allocation_receipt_key(receipts_enabled, scope.admin, &scope.principal, sandbox)?;
        let _timer = begin_read()?;
        let mut session = self.snapshot().await?;
        let mut filter = doc! {"_id": key.sandbox};
        if let Some(owner) = key.owner {
            filter.insert("owner", owner);
        }
        let allocation = self
            .collection(ALLOCATION_STATES)
            .find_one(filter)
            .projection(doc! {"owner":1})
            .max_time(DB_DEADLINE)
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::NotFound)?;
        let owner = allocation.get_str("owner").map_err(unavailable)?;
        let current = sources.live_owner(key.sandbox, &mut session).await?;
        let live = match &current {
            ReceiptLiveOwner::Absent => LiveReceiptOwner::Absent,
            ReceiptLiveOwner::Unreadable => LiveReceiptOwner::Unreadable,
            ReceiptLiveOwner::Owner(owner) => LiveReceiptOwner::Owner(owner),
        };
        let owner = retained_receipt_owner(owner, live)?;
        sources
            .measured(owner, key.sandbox, query, &mut session)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transaction_scope::Policy;
    use mongodb::Client;

    struct UnusedSources;

    impl ReceiptSources for UnusedSources {
        fn live_owner<'a>(
            &'a self,
            _: &'a str,
            _: &'a mut ClientSession,
        ) -> BoxFuture<'a, Result<ReceiptLiveOwner>> {
            panic!("a disabled receipt must not read the live Sandbox")
        }

        fn measured<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
            _: ReceiptQuery,
            _: &'a mut ClientSession,
        ) -> BoxFuture<'a, Result<Option<FrozenEvidenceReceipt>>> {
            panic!("a disabled receipt must not read measured evidence")
        }
    }

    fn send_future<T: std::future::Future + Send>(future: T) -> T {
        future
    }

    #[tokio::test]
    async fn disabled_receipt_skips_the_reporting_timer_and_sources() {
        let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
        let db = client.database("usage_receipt_unit");
        let policy = Policy {
            open: |_| panic!("a disabled receipt must not open a transaction"),
            commit: |_| panic!("a disabled receipt must not commit a transaction"),
            abort: |_| panic!("a disabled receipt must not abort a transaction"),
            backoff: |_| panic!("a disabled receipt must not retry a transaction"),
        };
        let store = ReportingStore::new(client, db, &[42; 32], policy);
        let scope = Scope {
            admin: true,
            principal: "fixture-owner".into(),
        };
        let query = ReceiptQuery {
            at_ms: 100,
            revision: None,
        };
        let result = send_future(store.read_usage_receipt(
            &scope,
            "fixture-sandbox",
            query,
            false,
            || -> Result<()> { panic!("a disabled receipt must not start the timer") },
            &UnusedSources,
        ))
        .await;
        assert!(matches!(result, Err(MetricsError::ReceiptsDisabled)));
    }
}
