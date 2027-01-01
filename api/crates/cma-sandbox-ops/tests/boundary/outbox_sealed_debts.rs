//! Retirement writes with the original prefetched rows and issuance authority.

use std::collections::BTreeSet;

use bson::{doc, Bson};
use cma_core_store::outbox_debt_storage::{
    RetireDebtPlanContext, SealedCredentialTargetAuthority, WriterError,
    CREDENTIAL_ISSUANCE_AUTHORITY,
};
use cma_sandbox_ops::outbox_debt_claim::SealedCredentialAuthority;
use cma_sandbox_ops::outbox_records::{
    fields::encode, identity::DebtOriginExt as _, PendingIntent,
};
use cma_sandbox_ops::outbox_shared_values::{CredentialTarget, InsertOutcome, UnbindTarget};
use cma_types::{CompensationDebtKind, OutboxStatus, SandboxId, SubjectId};

use super::outbox_debt_writes::{insert_rows, key_intent, parent, payable, update, Fixture};
use super::outbox_record_storage::{origin, own};

fn seal(targets: Vec<CredentialTarget>) -> SealedCredentialAuthority {
    SealedCredentialAuthority {
        sandbox_id: SandboxId("sandbox".into()),
        owner_id: SubjectId::new("owner"),
        targets: targets
            .into_iter()
            .map(|target| SealedCredentialTargetAuthority {
                target,
                issuance: None,
                connection_ref: None,
                original_grant: None,
            })
            .collect(),
    }
}

#[tokio::test]
async fn a_sandbox_that_was_read_before_is_checked_again() {
    let retire = origin(own(), "retire", 4);
    let parent = parent(&retire, "retiring", "retire_sandbox", "executing");
    let mut fixture = Fixture::open(vec![]).await;
    for (field, value) in [("_id", "foreign"), ("owner", "other")] {
        let mut wrong = parent.clone();
        wrong.insert(field, value);
        let context = RetireDebtPlanContext {
            parent: Some(&wrong),
            ..Default::default()
        };
        let answer = fixture
            .debts()
            .upsert_sealed(&retire, &[key_intent()], 1, context, Some(seal))
            .await;
        assert!(matches!(answer, Err(WriterError::Superseded)));
        fixture.sent(&[]);
    }
    let context = RetireDebtPlanContext {
        parent: Some(&parent),
        ..Default::default()
    };
    let answer = fixture
        .debts()
        .upsert_sealed(&retire, &[key_intent()], 1, context, Some(seal))
        .await;
    assert_eq!(answer.unwrap(), [InsertOutcome::Inserted]);
    fixture.sent(&["find", "insert"]);
}

#[tokio::test]
async fn several_new_debts_are_one_insert() {
    let retire = origin(own(), "retire", 4);
    let parent = parent(&retire, "retiring", "retire_sandbox", "executing");
    let channel = PendingIntent::ChannelUnbind(vec![UnbindTarget {
        channel_id: "channel".into(),
        connection_ref: "connection".into(),
        binding_id: "binding".into(),
        version: 1,
    }]);
    let intents = [channel, key_intent()];
    let empty = BTreeSet::new();
    let context = RetireDebtPlanContext {
        parent: Some(&parent),
        known_debt_ids: Some(&empty),
        ..Default::default()
    };
    let mut fixture = Fixture::open(vec![]).await;
    let answer = fixture
        .debts()
        .upsert_sealed(&retire, &intents, 1, context, Some(seal))
        .await;
    assert_eq!(
        answer.unwrap(),
        [InsertOutcome::Inserted, InsertOutcome::Inserted]
    );
    let commands = fixture.sent(&["insert"]);
    assert!(commands[0].get_bool("ordered").unwrap());
    let rows = insert_rows(&commands[0]);
    assert_eq!(rows.len(), 2);
    let first = payable(&retire, &intents[0], OutboxStatus::Pending);
    assert_eq!(rows[0], Bson::Document(first));
    let second = rows[1].as_document().unwrap();
    assert_eq!(
        second.get_str("_id").unwrap(),
        retire.debt_key(CompensationDebtKind::CredentialRevoke)
    );
    let PendingIntent::CredentialRevoke(targets) = intents[1].clone() else {
        unreachable!()
    };
    assert_eq!(
        second.get_document(CREDENTIAL_ISSUANCE_AUTHORITY).unwrap(),
        &encode(&seal(targets)).unwrap()
    );

    // A known key at the end of the list prevents the batch. Its existing row is read again for the seal.
    let known = BTreeSet::from([retire.debt_key(CompensationDebtKind::CredentialRevoke)]);
    let context = RetireDebtPlanContext {
        known_debt_ids: Some(&known),
        ..context
    };
    let mut fixture = Fixture::open(vec![second.clone()]).await;
    let answer = fixture
        .debts()
        .upsert_sealed(&retire, &intents, 1, context, Some(seal))
        .await;
    assert_eq!(
        answer.unwrap(),
        [
            InsertOutcome::Inserted,
            InsertOutcome::Existing(OutboxStatus::Pending)
        ]
    );
    fixture.sent(&["insert", "find", "find"]);
}

#[tokio::test]
async fn an_earlier_debt_keeps_its_own_authority() {
    let retire = origin(own(), "retire", 4);
    let mut row = payable(&retire, &key_intent(), OutboxStatus::Pending);
    let mut fixture = Fixture::open(vec![row.clone()]).await;
    fixture
        .debts()
        .seal_credential(&retire, seal)
        .await
        .unwrap();
    let commands = fixture.sent(&["find", "update"]);
    let write = update(&commands[1]);
    let filter = write.get_document("q").unwrap();
    assert_eq!(filter.get_str("status").unwrap(), "pending");
    assert_eq!(
        filter.get_document(CREDENTIAL_ISSUANCE_AUTHORITY).unwrap(),
        &doc! {"$exists": false}
    );
    let set = write
        .get_document("u")
        .unwrap()
        .get_document("$set")
        .unwrap();
    row.extend(set.clone());
    let mut fixture = Fixture::open(vec![row]).await;
    fixture
        .debts()
        .seal_credential(&retire, seal)
        .await
        .unwrap();
    let other = |targets| {
        let mut authority = seal(targets);
        authority.targets[0].issuance = Some(
            cma_core_store::outbox_debt_storage::SealedCredentialIssuance {
                mint_op_id: "mint_one".into(),
                request_digest: "a".repeat(64),
                generation: 1,
            },
        );
        authority
    };
    let result = fixture.debts().seal_credential(&retire, other).await;
    assert!(matches!(result, Err(WriterError::DuplicateConflict)));
    fixture.sent(&["find", "find"]);
}
