#[path = "cases/catalog_boundary.rs"]
mod catalog_boundary;
#[path = "cases/catalog_export_command_boundary.rs"]
mod catalog_export_command_boundary;
#[path = "cases/catalog_snapshot_boundary.rs"]
mod catalog_snapshot_boundary;
#[path = "cases/expiry_boundary.rs"]
mod expiry_boundary;
#[path = "cases/index_boundary.rs"]
mod index_boundary;
#[path = "cases/ledger_read_boundary.rs"]
mod ledger_read_boundary;
#[path = "cases/mongo_boundary.rs"]
mod mongo_boundary;
#[path = "cases/segment_operator_authority_boundary.rs"]
mod segment_operator_authority_boundary;
#[path = "cases/segment_operator_parse_boundary.rs"]
mod segment_operator_parse_boundary;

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
    refuse_once: Mutex<Option<&'static str>>,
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
        let mut refuse = self.refuse_once.lock().unwrap();
        if *refuse == Some(observed.backup_id.as_str()) {
            *refuse = None;
            return Err(HomeBackupError::Unavailable);
        }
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
        Ok(page(&["first", "first-other"], Some("second"))),
        Ok(page(&["next"], Some("third"))),
        Err(unavailable.clone()),
        Ok(page(&["new", "first"], None)),
        Ok(page(&["unwritten", "twice", "twice"], None)),
        Ok(page(&["oversized"; 21], None)),
        Ok(page(&["bad-token"], Some("\n"))),
        Ok(page(&["valid", ""], None)),
        Ok(page(&["last"], Some("will-expire"))),
        Err(conflict.clone()),
        Ok(page(&["first"], None)),
        Ok(page(&["first"], Some("catalog-retry"))),
        Ok(page(&["before", "retry", "after"], Some("after-retry"))),
        Ok(page(&["before", "retry", "after"], Some("after-retry"))),
        Ok(page(&["last-after-retry"], None)),
    ];
    let ports = Arc::new(ScanPorts {
        listings: Mutex::new(responses.into()),
        calls: Mutex::new(vec![]),
        refuse_once: Mutex::new(Some("retry")),
    });
    let mut scanner = OrphanScanner::new(OrphanSources {
        inventory: ports.clone(),
        catalog: ports.clone(),
    });
    for expected in [
        Ok(2),
        Ok(1),
        Err(unavailable.clone()),
        invalid.clone(),
        invalid,
        Err(HomeBackupError::Invalid(
            "orphan inventory exceeds page limit",
        )),
        Err(HomeBackupError::Invalid(
            "orphan inventory token did not advance",
        )),
        Err(HomeBackupError::Invalid("invalid orphan identity")),
        Ok(1),
        Err(conflict),
        Ok(1),
        Ok(1),
        Err(unavailable),
        Ok(3),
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
            Call::Admit("first-other".into()),
            Call::List(Some("second".into()), 20),
            Call::Admit("next".into()),
            Call::List(Some("third".into()), 20),
            Call::List(Some("third".into()), 20),
            Call::List(None, 20),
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
            Call::List(Some("catalog-retry".into()), 20),
            Call::Admit("before".into()),
            Call::Admit("retry".into()),
            Call::List(Some("catalog-retry".into()), 20),
            Call::Admit("before".into()),
            Call::Admit("retry".into()),
            Call::Admit("after".into()),
            Call::List(Some("after-retry".into()), 20),
            Call::Admit("last-after-retry".into()),
        ]
    );
}

#[tokio::test]
async fn orphan_page_returns_the_first_refusal_and_remembers_every_accepted_identity() {
    let bad_time = "2026-11-17T00:00:00Z".to_owned();
    let mut oversized = page(&["duplicate"; 21], Some("\n"));
    oversized.entries[0].creation_time = Some(bad_time.clone());
    let mut invalid_token = page(&["duplicate", "duplicate"], Some("\n"));
    invalid_token.entries[0].creation_time = Some(bad_time.clone());

    let mut invalid_before_duplicate = page(&["new", "known-tail", "new"], None);
    invalid_before_duplicate.entries[1].creation_time = Some(bad_time.clone());
    let mut duplicate_before_invalid = page(&["known-head", "later"], None);
    duplicate_before_invalid.entries[1].creation_time = Some(bad_time);

    let ports = Arc::new(ScanPorts {
        listings: Mutex::new(
            [
                Ok(oversized),
                Ok(invalid_token),
                Ok(page(&["known-head", "known-tail"], Some("first-cursor"))),
                Ok(invalid_before_duplicate),
                Ok(page(&["known-head", "known-tail"], Some("second-cursor"))),
                Ok(duplicate_before_invalid),
                Ok(page(&["known-head", "known-tail"], Some("third-cursor"))),
                Ok(page(&["known-tail"], None)),
            ]
            .into(),
        ),
        calls: Mutex::new(vec![]),
        refuse_once: Mutex::new(None),
    });
    let mut scanner = OrphanScanner::new(OrphanSources {
        inventory: ports.clone(),
        catalog: ports.clone(),
    });
    let duplicate = HomeBackupError::Invalid("orphan inventory repeats a backup identity");
    for expected in [
        Err(HomeBackupError::Invalid("orphan inventory exceeds page limit")),
        Err(HomeBackupError::Invalid("orphan inventory token did not advance")),
        Ok(2),
        Err(HomeBackupError::Invalid("orphan capture is in the future")),
        Ok(2),
        Err(duplicate.clone()),
        Ok(2),
        Err(duplicate),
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
            Call::List(None, 20),
            Call::List(None, 20),
            Call::Admit("known-head".into()),
            Call::Admit("known-tail".into()),
            Call::List(Some("first-cursor".into()), 20),
            Call::List(None, 20),
            Call::Admit("known-head".into()),
            Call::Admit("known-tail".into()),
            Call::List(Some("second-cursor".into()), 20),
            Call::List(None, 20),
            Call::Admit("known-head".into()),
            Call::Admit("known-tail".into()),
            Call::List(Some("third-cursor".into()), 20),
        ],
    );
}

#[tokio::test]
async fn scanner_refuses_the_page_after_4096_without_reading_it() {
    let listings = (1..=4096)
        .map(|next| Ok(page(&[], Some(&next.to_string()))))
        .chain(std::iter::once(Ok(page(&["fresh"], None))))
        .collect();
    let ports = Arc::new(ScanPorts {
        listings: Mutex::new(listings),
        calls: Mutex::new(vec![]),
        refuse_once: Mutex::new(None),
    });
    let mut scanner = OrphanScanner::new(OrphanSources {
        inventory: ports.clone(),
        catalog: ports.clone(),
    });
    let now = "2026-11-16T00:00:00Z";
    for _ in 0..4096 {
        assert_eq!(scanner.reconcile_page(now).await, Ok(0));
    }
    assert_eq!(
        scanner.reconcile_page(now).await,
        Err(HomeBackupError::Invalid("orphan scan exceeds page bound"))
    );
    assert_eq!(scanner.reconcile_page(now).await, Ok(1));

    let calls = ports.calls.lock().unwrap();
    assert_eq!(calls.len(), 4098);
    assert_eq!(calls[0], Call::List(None, 20));
    assert_eq!(calls[4095], Call::List(Some("4095".into()), 20));
    assert_eq!(calls[4096], Call::List(None, 20));
    assert_eq!(calls[4097], Call::Admit("fresh".into()));
}

#[tokio::test]
async fn orphan_tokens_bind_to_history_before_catalog_writes() {
    let first = "opaque/+first";
    let second = "opaque/+second";
    let largest = "é".repeat(2048);
    let oversized = format!("{largest}x");
    let responses = [
        Ok(page(&[], Some(first))),
        Ok(page(&[], Some(second))),
        Ok(page(&["replayed"], Some(first))),
        Ok(page(&["control"], Some("next\u{0085}page"))),
        Ok(page(&["fresh"], Some(first))),
        Ok(page(&["largest"], Some(&largest))),
        Ok(page(&["oversized"], Some(&oversized))),
        Ok(page(&["empty"], Some(""))),
        Ok(page(&["last"], None)),
    ];
    let ports = Arc::new(ScanPorts {
        listings: Mutex::new(responses.into()),
        calls: Mutex::new(vec![]),
        refuse_once: Mutex::new(None),
    });
    let mut scanner = OrphanScanner::new(OrphanSources {
        inventory: ports.clone(),
        catalog: ports.clone(),
    });

    let refusal = HomeBackupError::Invalid("orphan inventory token did not advance");
    for expected in [
        Ok(0),
        Ok(0),
        Err(refusal.clone()),
        Err(refusal.clone()),
        Ok(1),
        Ok(1),
        Err(refusal.clone()),
        Err(refusal),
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
            Call::List(Some(first.into()), 20),
            Call::List(Some(second.into()), 20),
            Call::List(None, 20),
            Call::List(None, 20),
            Call::Admit("fresh".into()),
            Call::List(Some(first.into()), 20),
            Call::Admit("largest".into()),
            Call::List(Some(largest), 20),
            Call::List(None, 20),
            Call::List(None, 20),
            Call::Admit("last".into()),
        ]
    );
}

#[tokio::test]
async fn orphan_scan_restarts_with_the_same_ports_and_empty_state() {
    let responses = [
        Ok(page(&["first"], Some("resume"))),
        Err(HomeBackupError::Conflict),
        Ok(page(&["first"], Some("resume"))),
        Ok(page(&["last"], None)),
        Ok(page(&["first"], Some("resume"))),
        Ok(page(&["last"], None)),
    ];
    let ports = Arc::new(ScanPorts {
        listings: Mutex::new(responses.into()),
        calls: Mutex::new(vec![]),
        refuse_once: Mutex::new(None),
    });
    let mut scanner = OrphanScanner::new(OrphanSources {
        inventory: ports.clone(),
        catalog: ports.clone(),
    });

    let now = "2026-11-16T00:00:00Z";
    assert_eq!(scanner.reconcile_page(now).await, Ok(1));
    assert_eq!(
        scanner.reconcile_page(now).await,
        Err(HomeBackupError::Conflict)
    );
    for _ in 0..4 {
        assert_eq!(scanner.reconcile_page(now).await, Ok(1));
    }
    assert_eq!(
        *ports.calls.lock().unwrap(),
        [
            Call::List(None, 20),
            Call::Admit("first".into()),
            Call::List(Some("resume".into()), 20),
            Call::List(None, 20),
            Call::Admit("first".into()),
            Call::List(Some("resume".into()), 20),
            Call::Admit("last".into()),
            Call::List(None, 20),
            Call::Admit("first".into()),
            Call::List(Some("resume".into()), 20),
            Call::Admit("last".into()),
        ]
    );
}

#[tokio::test]
async fn orphan_listing_failures_preserve_the_original_cursor_policy() {
    for (error, next_cursor) in [
        (HomeBackupError::Conflict, None),
        (HomeBackupError::Invalid("malformed listing"), None),
        (HomeBackupError::Exhausted, Some("cursor")),
        (HomeBackupError::Unavailable, Some("cursor")),
        (HomeBackupError::CommitUnknown, Some("cursor")),
    ] {
        let responses = [
            Ok(page(&["kept"], Some("cursor"))),
            Err(error.clone()),
            Ok(page(&["next"], None)),
        ];
        let ports = Arc::new(ScanPorts {
            listings: Mutex::new(responses.into()),
            calls: Mutex::new(vec![]),
            refuse_once: Mutex::new(None),
        });
        let mut scanner = OrphanScanner::new(OrphanSources {
            inventory: ports.clone(),
            catalog: ports.clone(),
        });

        let now = "2026-11-16T00:00:00Z";
        assert_eq!(scanner.reconcile_page(now).await, Ok(1));
        assert_eq!(scanner.reconcile_page(now).await, Err(error));
        assert_eq!(scanner.reconcile_page(now).await, Ok(1));
        assert_eq!(
            *ports.calls.lock().unwrap(),
            [
                Call::List(None, 20),
                Call::Admit("kept".into()),
                Call::List(Some("cursor".into()), 20),
                Call::List(next_cursor.map(str::to_owned), 20),
                Call::Admit("next".into()),
            ]
        );
    }
}

#[path = "cases/ledger_collection_command_boundary.rs"]
mod ledger_collection_command_boundary;

#[path = "cases/ledger_retirement_boundary.rs"]
mod ledger_retirement_boundary;

#[path = "cases/catalog_projection_boundary.rs"]
mod catalog_projection_boundary;

#[path = "cases/segment_operator_execution_boundary.rs"]
mod segment_operator_execution_boundary;

#[path = "cases/expiry_supervision_boundary.rs"]
mod expiry_supervision_boundary;

#[path = "cases/ledger_collection_snapshot_boundary.rs"]
mod ledger_collection_snapshot_boundary;

#[path = "cases/archive_readback_boundary.rs"]
mod archive_readback_boundary;

#[path = "cases/archive_command_boundary.rs"]
mod archive_command_boundary;

#[path = "cases/measured_capture_boundary.rs"]
mod measured_capture_boundary;
