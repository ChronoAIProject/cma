use super::super::tests::{synthetic_purge_claim_and_context, synthetic_purge_proof};
use super::super::{FailedStartup, Failure, Rollback, RollbackCause, StartupCustody};
use super::{FailedProjection, WITNESS};
use crate::store::agent_access_tools::fixtures::NOW;
use crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION;
use crate::store::startup_open::{StartupRollbackProof, StartupWorktreeRefusal, WORKTREE_REFUSAL};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::{
    AgentLogKind, AgentStatus, FirstMessageDelivery, FirstMessageRecord, SandboxEvent,
    WorktreeStatus,
};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};

#[test]
fn confirmed_purge_settles_creation_input_and_retained_checkout_preserves_it() {
    let (mut claim, context) = synthetic_purge_claim_and_context("startup-member");
    let queued =
        FirstMessageRecord::new(&claim.agent.creation_key, "Inspect the workspace", NOW).unwrap();
    claim.agent.conversation.first_message = Some(queued.clone());
    let purged = synthetic_purge_proof(&claim, &context);
    let rollback = Rollback(StartupCustody {
        claim: &claim,
        context: &context,
        scope_is_current: &|| true,
    });
    let reservation = rollback.reservation().unwrap();
    let failure = Failure(FailedStartup {
        rollback: rollback.0,
        proof: &purged,
        cause: RollbackCause::EffectRefused,
        appended_at: NOW.into(),
    });
    let project = |failure: &Failure<'_>, reservation: &Document| {
        FailedProjection::new(&claim.agent, &claim.worktree, failure, reservation).unwrap()
    };
    let projection = project(&failure, &reservation);
    let message = projection
        .agent
        .conversation
        .first_message
        .as_ref()
        .unwrap();
    assert_eq!(
        message.state,
        FirstMessageDelivery::Failed,
        "confirmed purge must settle the original retained first message"
    );
    assert_eq!(message.origin_key, queued.origin_key);
    assert_eq!(message.attempt, 0);
    assert_eq!(message.turn_sequence, None);
    assert_eq!(message.failed_at.as_deref(), Some(NOW));
    assert_eq!(projection.worktree.status, WorktreeStatus::Removed);
    assert_eq!(projection.agent.status, AgentStatus::Failed);
    assert!(matches!(
        projection.log.kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Failed
        }
    ));
    let witness = projection
        .witness::<MongoSandboxStore>(&failure, &reservation)
        .unwrap();
    let replay = project(&failure, &reservation);
    assert_eq!(replay.agent, projection.agent);
    assert_eq!(
        replay
            .witness::<MongoSandboxStore>(&failure, &reservation)
            .unwrap(),
        witness
    );

    let row = completed_row(&projection, witness);
    let mut historic = projection.agent.clone();
    historic.conversation.first_message = Some(queued.clone());
    for (authority, field, other) in [
        (false, "boot_id", Bson::String("other-boot".into())),
        (false, "runtime_id", Bson::String("other-runtime".into())),
        (true, "action_key", Bson::String("other-action".into())),
        (true, "runtime_generation", Bson::Int64(2)),
        (true, "owner_epoch", Bson::Int64(2)),
    ] {
        let mut foreign = row.clone();
        let proof = foreign
            .get_document_mut(WITNESS)
            .unwrap()
            .get_document_mut("purge_proof")
            .unwrap();
        let target = if authority {
            proof.get_document_mut("authority").unwrap()
        } else {
            proof
        };
        assert_ne!(target.insert(field, other.clone()), Some(other));
        super::super::hydrate_purged_first_message(&foreign, &mut historic);
        assert_eq!(
            historic.conversation.first_message.as_ref().unwrap().state,
            FirstMessageDelivery::Queued,
            "historical purge with a different {field} must preserve the queued first message"
        );
        assert_eq!(historic.conversation.first_message.as_ref(), Some(&queued));
    }
    for field in ["reservation", "sandbox_event", SETTLED_OPERATION] {
        let mut incomplete = row.clone();
        incomplete.get_document_mut(WITNESS).unwrap().remove(field);
        super::super::hydrate_purged_first_message(&incomplete, &mut historic);
        assert_eq!(historic.conversation.first_message.as_ref(), Some(&queued));
    }
    let mut foreign = row.clone();
    foreign
        .get_document_mut(WITNESS)
        .unwrap()
        .get_document_mut("reservation")
        .unwrap()
        .insert("operation_id", "different-operation");
    super::super::hydrate_purged_first_message(&foreign, &mut historic);
    assert_eq!(historic.conversation.first_message.as_ref(), Some(&queued));
    super::super::hydrate_purged_first_message(&row, &mut historic);
    assert_eq!(
        historic, projection.agent,
        "old committed receipt settles the same message"
    );

    let refusal = StartupWorktreeRefusal {
        effect_key: context
            .keys()
            .supervisor_operation_key("open_agent_complete")
            .to_string(),
        request_sha256: "a".repeat(64),
        detail: "Retained checkout".into(),
        observed_on_purge: false,
    };
    let mut reservation = reservation;
    reservation.insert("open_payload_sha256", &refusal.request_sha256);
    reservation.insert(WORKTREE_REFUSAL, serialize_to_bson(&refusal).unwrap());
    let proof = StartupRollbackProof::Worktree(refusal);
    let failure = Failure(FailedStartup {
        proof: &proof,
        ..failure.0
    });
    let mut retained = project(&failure, &reservation);
    let witness = retained
        .witness::<MongoSandboxStore>(&failure, &reservation)
        .unwrap();
    let row = completed_row(&retained, witness);
    super::super::hydrate_purged_first_message(&row, &mut retained.agent);
    assert_eq!(retained.agent.conversation.first_message, Some(queued));
    assert_eq!(retained.worktree.status, WorktreeStatus::Failed);
}

fn completed_row(projection: &FailedProjection, mut witness: Document) -> Document {
    witness.insert(
        "sandbox_event",
        serialize_to_bson(&SandboxEvent {
            sandbox_id: projection.agent.sandbox_id.clone(),
            seq: 1,
            appended_at: NOW.into(),
            kind: projection.event_kind(),
        })
        .unwrap(),
    );
    doc! { (SETTLED_OPERATION): witness.get_document(SETTLED_OPERATION).unwrap(), (WITNESS): &witness }
}
