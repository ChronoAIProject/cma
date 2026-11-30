use super::{
    direct_erasure::{assert_retained, observe, prepared_effect},
    fixture::*,
    *,
};
use crate::store::account_erasure::{
    acknowledge_test_batch, erase_records_for_test, Batch, CohortBlock, Cursor, Error, Target,
    TransactionDrainQualification,
};
use futures_util::TryStreamExt;
use layer2_core::{
    account_deletion::ErasureInventory,
    resource_access::{
        revocations::{ResourceRevocationService, ResourceRevocations, RevocationStage},
        ResourceSelector,
    },
    SubjectId,
};
use mongodb::{Collection, Database};

const RECIPIENT: &str = "erasure-recipient";

async fn execution_rows(fixture: &Fixture, ticket: &wire::ExecutionTicketV1) -> [Document; 2] {
    let collections = &fixture.store.collections;
    [
        read_row(&collections.members, ticket.registration.as_str()).await,
        collections
            .effects
            .find_one(doc! {"registration":ticket.registration.as_str()})
            .await
            .unwrap()
            .unwrap(),
    ]
}

async fn grant_rows(fixture: &Fixture, family: &wire::GrantFamilyKey) -> [Document; 2] {
    let grants = &fixture.store.collections.grants;
    [
        read_row(grants, family.origin.as_str()).await,
        read_row(grants, &records::grant_receipt_id(&family.origin)).await,
    ]
}

async fn assert_index(
    collection: &Collection<Document>,
    name: &str,
    keys: Document,
    unique: bool,
    partial: Option<Document>,
) {
    let indexes: Vec<_> = collection
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let index = indexes
        .iter()
        .find(|index| {
            index
                .options
                .as_ref()
                .and_then(|options| options.name.as_deref())
                == Some(name)
        })
        .unwrap_or_else(|| panic!("missing index {name}"));
    let options = index.options.as_ref().unwrap();
    assert!(
        index.keys.iter().eq(keys.iter()),
        "{name}: {:?}",
        index.keys
    );
    assert_eq!(options.unique.unwrap_or(false), unique, "{name}");
    assert_eq!(options.partial_filter_expression, partial, "{name}");
    assert_ne!(options.sparse, Some(true), "{name}");
}

#[derive(Default)]
struct ErasureRun {
    inventory: ErasureInventory,
    cursor: Cursor,
}

impl ErasureRun {
    fn acknowledge(&mut self, batch: &Batch) {
        acknowledge_test_batch(&mut self.inventory, batch, RECIPIENT);
        for (name, count) in &batch.deleted {
            *self.inventory.counts.entry(name.clone()).or_default() += count;
        }
    }

    async fn drain(
        &mut self,
        db: &Database,
        qualification: TransactionDrainQualification,
    ) -> Result<(), Error> {
        let subject = SubjectId::new(RECIPIENT);
        for _ in 0..2000 {
            let batch = erase_records_for_test(
                db,
                &[Target {
                    subject: &subject,
                    inventory: &self.inventory,
                }],
                &mut self.cursor,
                "2026-11-14T00:00:00Z",
                qualification,
            )
            .await?;
            self.acknowledge(&batch);
            if !batch.has_more {
                return Ok(());
            }
        }
        panic!("erasure failed to finish within its bounded batch budget");
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn disabled_key_writer_opens_an_unkeyed_family() {
    let fixture = Fixture::with_opener(false).await;
    let authority = fixture.authority(RECIPIENT).await;
    let ticket = fixture.started_ticket_for(&authority, "unkeyed").await;
    let effect = prepared_effect(&fixture, &ticket).await;
    observe(&fixture, &effect).await;
    let family = ticket.basis.family().unwrap();
    let operation = fixture.freeze().await;
    for row in grant_rows(&fixture, family)
        .await
        .into_iter()
        .chain(execution_rows(&fixture, &ticket).await)
        .chain([read_row(
            &fixture.store.collections.operations,
            operation.key.operation_id.as_str(),
        )
        .await])
    {
        assert!(!row.contains_key(erasure::ERASURE_KEYS));
    }
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn opened_writer_and_independent_erasure_resume_after_qualification_changes() {
    let mut fixture = Fixture::with_opener(true).await;
    let db = fixture.erasure_database().await;
    let authority = fixture.authority(RECIPIENT).await;
    let original = fixture.started_ticket_for(&authority, "original").await;
    let original_effect = prepared_effect(&fixture, &original).await;

    let reader = fixture.reopen_without_key_writes().await;
    let authority = fixture.authority(RECIPIENT).await;
    let inherited = fixture.started_ticket_for(&authority, "inherited").await;
    let inherited_effect = prepared_effect(&fixture, &inherited).await;
    let family = original.basis.family().unwrap();
    assert_eq!(inherited.basis.family(), Some(family));
    let ResourceSelector::Sandbox { sandbox_id } = &fixture.selector else {
        panic!("expected a sandbox share");
    };
    let family_keys = doc! {
        "sandbox_id":sandbox_id.as_str(),
        "owner_subject":"owner",
        "share_id":family.share_id.as_str(),
    };
    for row in grant_rows(&fixture, family).await {
        assert_eq!(
            row.get_document(erasure::ERASURE_KEYS).unwrap(),
            &family_keys
        );
    }
    let mut member_keys = family_keys.clone();
    member_keys.insert("actor_subject", RECIPIENT);
    let original_rows = execution_rows(&fixture, &original).await;
    let inherited_rows = execution_rows(&fixture, &inherited).await;
    for row in original_rows.iter().chain(inherited_rows.iter()) {
        assert_eq!(
            row.get_document(erasure::ERASURE_KEYS).unwrap(),
            &member_keys
        );
    }
    // The indexed effect page orders candidates by _id. Settle its first
    // candidate so the second interrupts a batch with a committed deletion.
    let ([first, remaining], [settled, pending]) =
        if original_rows[1].get_str("_id").unwrap() < inherited_rows[1].get_str("_id").unwrap() {
            ([&original, &inherited], [original_effect, inherited_effect])
        } else {
            ([&inherited, &original], [inherited_effect, original_effect])
        };
    observe(&fixture, &settled).await;
    observe(
        &fixture,
        &wire::EffectObservationV1 {
            outcome: wire::EffectOutcome::SubmissionUnknown,
            ..pending.clone()
        },
    )
    .await;

    let sibling = fixture
        .started_ticket_for(&fixture.authority("another-recipient").await, "sibling")
        .await;
    let sibling_effect = prepared_effect(&fixture, &sibling).await;
    observe(&fixture, &sibling_effect).await;
    let operation = fixture.freeze().await;
    let operation_id = &operation.key.operation_id;
    let mut ordinals = Vec::new();
    for ticket in [first, remaining, &sibling] {
        let member = reader.record(&ticket.registration).await.unwrap().unwrap();
        ordinals.push(member.ordinal);
        fixture.complete(&operation, &member).await;
    }
    let before = fixture
        .coordinator
        .finish_revocation(operation_id)
        .await
        .unwrap();
    let RevocationPhaseV1::Effective { receipt } = &before.phase else {
        panic!("expected an effective revocation");
    };
    let receipt = receipt.as_ref().clone();
    let collections = &fixture.store.collections;
    let operation_row = || read_row(&collections.operations, operation_id.as_str());
    let mut operation_keys = family_keys;
    operation_keys.insert("actor_subject", "owner");
    assert_eq!(
        operation_row()
            .await
            .get_document(erasure::ERASURE_KEYS)
            .unwrap(),
        &operation_keys
    );
    let sibling_rows = execution_rows(&fixture, &sibling).await;
    let grants = grant_rows(&fixture, family).await;
    let unsettled = execution_rows(&fixture, remaining).await;

    let base = TransactionDrainQualification::from_verified_limits([1; 32], 60, 120).unwrap();
    let qualified = base.with_execution_erasure([2; 32]).unwrap();
    let mut run = ErasureRun::default();
    let Err(Error::Interrupted { error, batch }) = run.drain(&db, qualified).await else {
        panic!("expected partial progress and a retained unsettled effect");
    };
    assert_retained(*error);
    let one_member = [(erasure::MEMBERS.into(), 1), (erasure::EFFECTS.into(), 1)].into();
    assert_eq!(batch.deleted, one_member);
    assert!(batch.has_more && batch.waiting);
    run.acknowledge(&batch);
    assert_eq!(run.inventory.counts, one_member);
    (run.inventory, run.cursor) =
        serde_json::from_slice(&serde_json::to_vec(&(run.inventory, run.cursor)).unwrap()).unwrap();

    assert!(reader.record(&first.registration).await.unwrap().is_none());
    assert!(reader
        .effects_for(&first.registration, 0, 8)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(execution_rows(&fixture, remaining).await, unsettled);
    let mut expected = before;
    expected.erased_ordinals.insert(ordinals[0]);
    assert!(records::read_operation(&operation_row().await).unwrap() == expected);

    let settled_remaining = wire::EffectObservationV1 {
        sequence: generation(2),
        ..pending
    };
    observe(&fixture, &settled_remaining).await;
    let remaining_rows = execution_rows(&fixture, remaining).await;
    let denied = run.drain(&db, base).await.unwrap_err();
    let cause = match &denied {
        Error::Interrupted { error, batch } => {
            assert!(batch.deleted.is_empty());
            run.acknowledge(batch);
            error.as_ref()
        }
        other => other,
    };
    assert!(
        matches!(
            cause,
            Error::CohortBlocked(CohortBlock::ExecutionErasureQualificationRequired)
        ),
        "{denied:?}"
    );
    assert_eq!(execution_rows(&fixture, remaining).await, remaining_rows);
    assert!(records::read_operation(&operation_row().await).unwrap() == expected);

    let status_reader = fixture
        .sandbox
        .open_resource_execution(false)
        .await
        .unwrap();
    let service = ResourceRevocationService::new(fixture.access.clone(), status_reader)
        .await
        .unwrap();
    let owner = context("owner");
    let status = || service.status(&owner, None, &fixture.selector, operation_id.as_str());
    let partial = status().await.unwrap();
    assert_eq!(
        (
            partial.stage,
            partial.participants,
            partial.stopped,
            partial.unresolved_effects
        ),
        (RevocationStage::Effective, 3, 3, 0)
    );
    assert_eq!(partial.receipt.as_ref(), Some(&receipt));

    run.drain(&db, qualified).await.unwrap();
    assert_eq!(
        run.inventory.counts,
        [(erasure::MEMBERS.into(), 2), (erasure::EFFECTS.into(), 2)].into()
    );
    assert!(reader
        .record(&remaining.registration)
        .await
        .unwrap()
        .is_none());
    assert!(reader
        .effects_for(&remaining.registration, 0, 8)
        .await
        .unwrap()
        .is_empty());
    expected.erased_ordinals.insert(ordinals[1]);
    assert!(records::read_operation(&operation_row().await).unwrap() == expected);
    let complete = status().await.unwrap();
    assert_eq!(
        (
            complete.stage,
            complete.participants,
            complete.stopped,
            complete.unresolved_effects
        ),
        (RevocationStage::Effective, 3, 3, 0)
    );
    assert_eq!(complete.receipt, partial.receipt);

    // A fresh scan for the same task must find no further deletions.
    let completed_inventory = run.inventory.clone();
    run.cursor = Cursor::default();
    run.drain(&db, qualified).await.unwrap();
    assert_eq!(run.inventory, completed_inventory);
    assert_eq!(grant_rows(&fixture, family).await, grants);
    assert_eq!(execution_rows(&fixture, &sibling).await, sibling_rows);

    assert_index(
        &collections.members,
        "frozen_member_order_v1",
        doc! {"family_origin":1,"generation":1,"ordinal":1},
        true,
        Some(doc! {"family_origin":{"$type":"string"}}),
    )
    .await;
    assert_index(
        &collections.effects,
        "effect_ordinal_v1",
        doc! {"registration":1,"ordinal":1},
        true,
        None,
    )
    .await;
    assert_index(
        &collections.operations,
        "phase_1__id_1",
        doc! {"phase":1,"_id":1},
        false,
        None,
    )
    .await;
    for collection in [&collections.members, &collections.effects] {
        assert_index(
            collection,
            "erasure_keys_v1.actor_subject_1__id_1",
            doc! {(erasure::ACTOR):1,"_id":1},
            false,
            None,
        )
        .await;
    }
    fixture.cleanup().await;
}
