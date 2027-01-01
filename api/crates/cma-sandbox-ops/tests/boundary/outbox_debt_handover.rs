//! Guard handover through the same transaction as the winning retirement.

use bson::{doc, Document};
use cma_core_store::outbox_debt_state::GuardResolution;
use cma_core_store::outbox_debt_storage::{RetireDebtPlanContext, WriterError};
use cma_sandbox_ops::outbox_debt_claim::SealedCredentialAuthority;
use cma_sandbox_ops::outbox_records::{
    fields::encode,
    identity::{DebtOriginExt as _, DebtOriginStorageExt as _},
};
use cma_sandbox_ops::outbox_shared_values::{CredentialTarget, Origin, RetireCredentialGroup};
use cma_types::{CompensationDebtKind, OutboxStatus};

use super::outbox_debt_writes::{
    guard, guard_row, insert_rows, key_intent, parent, payable, update, Fixture,
};
use super::outbox_record_storage::{origin, own};
use CompensationDebtKind::CredentialRevoke;

fn released(retire: &Origin) -> Document {
    let mut row = parent(retire, "retiring", "retire_sandbox", "executing");
    row.insert("owner_slot_released", true);
    row
}

async fn transfer(
    fixture: &mut Fixture,
    winner: &Origin,
    parent: &Document,
    row: &Document,
) -> Result<RetireCredentialGroup, WriterError> {
    let context = RetireDebtPlanContext {
        parent: Some(parent),
        guard_row: Some(row),
        known_debt_ids: None,
    };
    let seal: Option<fn(Vec<CredentialTarget>) -> SealedCredentialAuthority> = None;
    fixture
        .debts()
        .transfer_mint_guard(&guard(), winner, &[], 1, context, seal)
        .await
}

#[tokio::test]
async fn only_the_released_sandbox_of_the_guard_is_handed_over() {
    let mut winner = origin(own(), "retire", 4);
    let row = guard_row(&guard(), OutboxStatus::GuardPending, true, None);
    let mut fixture = Fixture::open(vec![]).await;
    let mut parent = released(&winner);
    parent.insert("owner_slot_released", false);
    assert!(matches!(
        transfer(&mut fixture, &winner, &parent, &row).await,
        Err(WriterError::Invalid(_))
    ));
    winner.owner_id = cma_types::SubjectId::new("other");
    let parent = released(&winner);
    assert!(matches!(
        transfer(&mut fixture, &winner, &parent, &row).await,
        Err(WriterError::Invalid(_))
    ));
    fixture.sent(&[]);
}

#[tokio::test]
async fn a_dispatched_mint_moves_to_the_retirement() {
    let winner = origin(own(), "retire", 4);
    let parent = released(&winner);
    let guard = guard();
    let row = guard_row(&guard, OutboxStatus::GuardPending, true, None);
    let mut fixture = Fixture::open(vec![]).await;
    let group = transfer(&mut fixture, &winner, &parent, &row)
        .await
        .unwrap();
    assert_eq!(
        group.debts,
        [
            guard.origin.reference(CredentialRevoke),
            winner.reference(CredentialRevoke)
        ]
    );
    let commands = fixture.sent(&["find", "insert", "update"]);
    let debt = insert_rows(&commands[1])[0].as_document().unwrap();
    assert_eq!(debt.get_str("source_guard").unwrap(), guard.debt_key);
    assert_eq!(
        debt.get_str("_id").unwrap(),
        winner.debt_key(CredentialRevoke)
    );
    let set = update(&commands[2])
        .get_document("u")
        .unwrap()
        .get_document("$set")
        .unwrap();
    let expected = GuardResolution::TransferredTo {
        retirement: cma_core_store::outbox_debt_state::RetireLink {
            op_id: "retire".into(),
            fence: 4,
        },
        successor_key: winner.debt_key(CredentialRevoke),
    };
    assert_eq!(
        set.get_document("guard_resolution").unwrap(),
        &encode(&expected).unwrap()
    );
    let open = guard_row(&guard, OutboxStatus::GuardPending, false, None);
    let mut fixture = Fixture::open(vec![]).await;
    let group = transfer(&mut fixture, &winner, &parent, &open)
        .await
        .unwrap();
    assert_eq!(group.debts, [guard.origin.reference(CredentialRevoke)]);
    fixture.sent(&["update"]);
}

#[tokio::test]
async fn a_cleared_guard_names_one_successor() {
    let winner = origin(own(), "retire", 4);
    let parent = released(&winner);
    let mut row = guard_row(
        &guard(),
        OutboxStatus::Settled,
        true,
        Some(GuardResolution::GuardClearedOnSuccess),
    );
    let mut fixture = Fixture::open(vec![]).await;
    transfer(&mut fixture, &winner, &parent, &row)
        .await
        .unwrap();
    let commands = fixture.sent(&["update", "find", "insert"]);
    let write = update(&commands[0]);
    let filter = write.get_document("q").unwrap();
    assert_eq!(
        filter.get_document("retirement_successor").unwrap(),
        &doc! {"$exists": false}
    );
    let set = write
        .get_document("u")
        .unwrap()
        .get_document("$set")
        .unwrap();
    row.extend(set.clone());
    let mut fixture = Fixture::open(vec![]).await;
    transfer(&mut fixture, &winner, &parent, &row)
        .await
        .unwrap();
    fixture.sent(&["find", "insert"]);
    row.get_document_mut("retirement_successor")
        .unwrap()
        .insert("key", "other");
    let mut fixture = Fixture::open(vec![]).await;
    assert!(matches!(
        transfer(&mut fixture, &winner, &parent, &row).await,
        Err(WriterError::DuplicateConflict)
    ));
    fixture.sent(&[]);
}

#[tokio::test]
async fn a_handover_proves_every_skipped_fence() {
    let winner = origin(own(), "retire", 6);
    let mut parent = released(&winner);
    let row = guard_row(&guard(), OutboxStatus::GuardPending, true, None);
    let mut fixture = Fixture::open(vec![]).await;
    assert!(matches!(
        transfer(&mut fixture, &winner, &parent, &row).await,
        Err(WriterError::Superseded)
    ));
    fixture.sent(&[]);
    let first = origin(own(), "first", 4);
    let next = origin(own(), "next", 5);
    // Preemption names the historical reservations, which have the same Sandbox
    // debt key but no native operation fields.
    let reservation = |origin: &Origin| {
        let mut stored = payable(origin, &key_intent(), OutboxStatus::Pending);
        for field in ["resource_kind", "resource_id", "op_id"] {
            stored.remove(field);
        }
        stored
    };
    let debts = vec![reservation(&first), reservation(&next)];
    let evidence = |refs: &[Origin]| {
        let reserved: Vec<_> = refs
            .iter()
            .map(|origin| encode(&origin.reference(CredentialRevoke)).unwrap())
            .collect();
        doc! {
            "predecessor_op_id": "create", "predecessor_write_fence": 3_i64,
            "retire_op_id": "retire", "retire_fence": 6_i64, "reserved_debts": reserved,
        }
    };
    parent.insert(
        "retirement_preemption",
        evidence(&[first.clone(), first.clone()]),
    );
    let mut fixture = Fixture::open(debts.clone()).await;
    assert!(matches!(
        transfer(&mut fixture, &winner, &parent, &row).await,
        Err(WriterError::Invalid(_))
    ));
    fixture.sent(&["find", "find"]);
    parent.insert("retirement_preemption", evidence(&[first, next]));
    let native = payable(
        &origin(own(), "first", 4),
        &key_intent(),
        OutboxStatus::Pending,
    );
    let mut fixture = Fixture::open(vec![native]).await;
    assert!(matches!(
        transfer(&mut fixture, &winner, &parent, &row).await,
        Err(WriterError::Invalid("retirement reservation identity"))
    ));
    fixture.sent(&["find"]);
    let mut fixture = Fixture::open(debts[..1].to_vec()).await;
    assert!(matches!(
        transfer(&mut fixture, &winner, &parent, &row).await,
        Err(WriterError::Missing)
    ));
    fixture.sent(&["find", "find"]);
    let mut fixture = Fixture::open(debts).await;
    transfer(&mut fixture, &winner, &parent, &row)
        .await
        .unwrap();
    fixture.sent(&["find", "find", "find", "insert", "update"]);
}
