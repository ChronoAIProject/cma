use std::{future::pending, sync::Mutex, time::Duration};

use cma_kit_http::lease::{Charge, LeaseTable, Refusal};
use tokio::sync::oneshot;

#[derive(Default)]
struct CapacityCharges(Mutex<Vec<(String, u32, u32)>>);

#[async_trait::async_trait]
impl Charge for CapacityCharges {
    type Error = ();

    async fn charge(&self, key: &str, limit: u32, tokens: u32) -> Result<Option<u64>, ()> {
        if key == "held" {
            return pending().await;
        }
        if key.starts_with("probe-") {
            self.0.lock().unwrap().push((key.to_owned(), limit, tokens));
        }
        Ok(None)
    }
}

#[tokio::test(start_paused = true)]
async fn full_table_respects_in_flight_expiry_and_cleanup_cadence() {
    const DEFAULT_KEYS: usize = 16_384;
    let table = LeaseTable::default();
    let charges = CapacityCharges::default();
    let mut held = Box::pin(table.check(&charges, "held", 600));
    assert!(futures_util::poll!(&mut held).is_pending());

    table.check(&charges, "probe-existing", 600).await.unwrap();
    for key in 0..DEFAULT_KEYS - 2 {
        table
            .check(&charges, &format!("before-{key}"), 600)
            .await
            .unwrap();
    }
    table.check(&charges, "probe-existing", 600).await.unwrap();
    table.check(&charges, "probe-full", 600).await.unwrap();
    tokio::time::advance(Duration::from_secs(89)).await;
    table
        .check(&charges, "probe-before-expiry", 600)
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    for key in 0..DEFAULT_KEYS - 1 {
        table
            .check(&charges, &format!("after-{key}"), 600)
            .await
            .unwrap();
    }
    table
        .check(&charges, "probe-held-at-expiry", 600)
        .await
        .unwrap();
    drop(held);
    table
        .check(&charges, "probe-before-cleanup", 600)
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    table.check(&charges, "probe-reclaimed", 600).await.unwrap();

    let observed = charges.0.lock().unwrap();
    let probes: Vec<_> = observed
        .iter()
        .map(|(key, limit, tokens)| (key.as_str(), *limit, *tokens))
        .collect();
    assert_eq!(
        probes,
        [
            ("probe-existing", 600, 3),
            ("probe-full", 600, 1),
            ("probe-before-expiry", 600, 1),
            ("probe-held-at-expiry", 600, 1),
            ("probe-before-cleanup", 600, 1),
            ("probe-reclaimed", 600, 3),
        ],
    );
}

struct ContendedCharges {
    first: Mutex<Option<oneshot::Receiver<()>>>,
    calls: Mutex<Vec<u32>>,
}

#[async_trait::async_trait]
impl Charge for ContendedCharges {
    type Error = ();

    async fn charge(&self, key: &str, limit: u32, tokens: u32) -> Result<Option<u64>, ()> {
        assert_eq!((key, limit), ("caller", 320));
        self.calls.lock().unwrap().push(tokens);
        let first = self.first.lock().unwrap().take();
        if let Some(resume) = first {
            resume.await.unwrap();
            return Err(());
        }
        Ok(None)
    }
}

#[tokio::test(start_paused = true)]
async fn waiting_owners_share_the_next_confirmed_charge() {
    let table = LeaseTable::default();
    let (resume, first) = oneshot::channel();
    let charges = ContendedCharges {
        first: Mutex::new(Some(first)),
        calls: Mutex::new(Vec::new()),
    };
    let mut leader = Box::pin(table.check(&charges, "caller", 320));
    assert!(futures_util::poll!(&mut leader).is_pending());
    let attempts = (0..16).map(|_| table.check(&charges, "caller", 320));
    let mut waiters = Box::pin(futures_util::future::join_all(attempts));
    assert!(futures_util::poll!(&mut waiters).is_pending());
    assert_eq!(*charges.calls.lock().unwrap(), [3]);

    resume.send(()).unwrap();
    assert_eq!(leader.await, Err(Refusal::Unavailable));
    let admitted = waiters.await;
    assert_eq!(admitted.len(), 16);
    assert!(admitted.iter().all(Result::is_ok));
    assert_eq!(*charges.calls.lock().unwrap(), [3, 16]);
    table.check(&charges, "caller", 320).await.unwrap();
    assert_eq!(*charges.calls.lock().unwrap(), [3, 16, 3]);
}
