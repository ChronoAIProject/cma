#[path = "cases/catalog_boundary.rs"]
mod catalog_boundary;
#[path = "cases/expiry_boundary.rs"]
mod expiry_boundary;
#[path = "cases/index_boundary.rs"]
mod index_boundary;
#[path = "cases/mongo_boundary.rs"]
mod mongo_boundary;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use cma_ops::orphans::{OrphanCatalog, OrphanInventory, OrphanPage, OrphanScanner, OrphanSources};
use cma_sandbox_domain::home_backup::{HomeBackupError, HomeBackupOrphanObservation};

#[derive(Debug, PartialEq, Eq)]
enum Call {
    List(Option<String>, u32),
    Admit(String),
}

struct ScanPorts {
    listings: Mutex<VecDeque<Result<OrphanPage, HomeBackupError>>>,
    calls: Mutex<Vec<Call>>,
}

#[async_trait::async_trait]
impl OrphanInventory for ScanPorts {
    async fn list_page(
        &self,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<OrphanPage, HomeBackupError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::List(cursor.map(str::to_owned), limit));
        self.listings.lock().unwrap().pop_front().unwrap()
    }
}

#[async_trait::async_trait]
impl OrphanCatalog for ScanPorts {
    async fn reconcile_observed(
        &self,
        observed: &HomeBackupOrphanObservation,
        _: &str,
    ) -> Result<(), HomeBackupError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Admit(observed.backup_id.clone()));
        Ok(())
    }
}

fn page(ids: &[&str], next: Option<&str>) -> OrphanPage {
    OrphanPage {
        next: next.map(str::to_owned),
        entries: ids
            .iter()
            .map(|id| HomeBackupOrphanObservation {
                backup_id: (*id).into(),
                sandbox_id: "sandbox-fixture".into(),
                home_source_id: "source-fixture".into(),
                home_identity: "home-fixture".into(),
                snapshot_name: "snapshot-fixture".into(),
                snapshot_class: "class-fixture".into(),
                snapshot_generation: "generation-fixture".into(),
                source_reference: None,
                creation_time: None,
                ready: false,
            })
            .collect(),
    }
}

#[tokio::test]
async fn orphan_page_checks_precede_every_catalog_write() {
    let invalid = Err(HomeBackupError::Invalid(
        "orphan inventory repeats a backup identity",
    ));
    let unavailable = HomeBackupError::Unavailable;
    let conflict = HomeBackupError::Conflict;
    let responses = [
        Ok(page(&["first"], Some("second"))),
        Err(unavailable.clone()),
        Ok(page(&["new", "first"], None)),
        Ok(page(&["twice", "twice"], None)),
        Ok(page(&["oversized"; 21], None)),
        Ok(page(&["bad-token"], Some("\n"))),
        Ok(page(&["last"], Some("will-expire"))),
        Err(conflict.clone()),
        Ok(page(&["first"], None)),
        Ok(page(&["first"], None)),
    ];
    let ports = Arc::new(ScanPorts {
        listings: Mutex::new(responses.into()),
        calls: Mutex::new(vec![]),
    });
    let mut scanner = OrphanScanner::new(OrphanSources {
        inventory: ports.clone(),
        catalog: ports.clone(),
    });
    for expected in [
        Ok(1),
        Err(unavailable),
        invalid.clone(),
        invalid,
        Err(HomeBackupError::Invalid(
            "orphan inventory exceeds page limit",
        )),
        Err(HomeBackupError::Invalid(
            "orphan inventory token did not advance",
        )),
        Ok(1),
        Err(conflict),
        Ok(1),
        Ok(1),
    ] {
        assert_eq!(
            scanner.reconcile_page("2026-11-16T00:00:00Z").await,
            expected
        );
    }
    assert_eq!(
        *ports.calls.lock().unwrap(),
        [
            Call::List(None, 20),
            Call::Admit("first".into()),
            Call::List(Some("second".into()), 20),
            Call::List(Some("second".into()), 20),
            Call::List(None, 20),
            Call::List(None, 20),
            Call::List(None, 20),
            Call::List(None, 20),
            Call::Admit("last".into()),
            Call::List(Some("will-expire".into()), 20),
            Call::List(None, 20),
            Call::Admit("first".into()),
            Call::List(None, 20),
            Call::Admit("first".into()),
        ]
    );
}
