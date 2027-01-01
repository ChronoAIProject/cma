use super::image_update_batch::batch;
use super::image_update_permits::{conflicts, original, READS};
use super::image_update_terminal::{done, rotating, unrecorded};
use super::operation_phase::Unanswered;
use super::revive_publication::{authority, reopened, unread, unwritten, AT};
use super::sandbox_operation_completion::{fenced, update};
use cma_core_store::sandbox_transactions::image_update_publication::{
    paused_original, reopened_companions, require_parked_agents, require_suspended_original,
    ImageUpdateReopenCalls, PausedUpdate,
};
use cma_core_store::sandbox_transactions::image_update_publication_rules::{
    anchor_is_recorded, answer_is_complete, continued_pause, looks_for_continued_pause,
    update_reopens,
};
use cma_core_store::sandbox_transactions::image_update_reopen::{
    ImageUpdatePublication, ImageUpdateReopenChanges,
};
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
use cma_sandbox_domain::OpExecPhase::{Executing, FencingRollback};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentStatus, RuntimeBinding, Sandbox, SandboxRecoveryPause, SandboxStatus,
};
use layer2_core::{SandboxId, SubjectId};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{doc, serialize_to_bson, Document};
use std::collections::BTreeMap;

async fn pause(
    ctx: &OperationContext,
    proved: &OperationContext,
) -> Result<Confirmed<()>, SandboxStoreError> {
    let store = Unanswered::new(None).await;
    let paused = PausedUpdate {
        suspended: original(),
        proof: fenced(proved),
        cause: RollbackCause::Deadline,
    };
    store
        .core
        .publish_image_update_paused(&store, ctx, paused, &READS, &unrecorded())
        .await
}

#[tokio::test]
async fn a_foreign_operation_publishes_no_update() {
    let held = update(FencingRollback);
    let mut later = held.clone();
    later.lease.op_fence += 1;
    assert_eq!(pause(&held, &later).await, Ok(Confirmed::Superseded));
    // Only a rollback has a proof that its runtime stopped.
    let running = update(Executing);
    assert_eq!(pause(&running, &held).await, Ok(Confirmed::Superseded));
    let mut other = held.clone();
    other.lease.op_kind = MajorOpKind::PauseSandbox;
    assert_eq!(pause(&other, &other).await, Ok(Confirmed::Superseded));
}

#[tokio::test]
async fn an_unanswered_read_publishes_no_update() {
    let held = update(FencingRollback);
    let paused = pause(&held, &held).await;
    assert!(matches!(paused, Err(SandboxStoreError::Unavailable(_))));
    let (store, ctx) = (Unanswered::new(None).await, update(Executing));
    let (batch, credential) = (batch(&ctx, 7, 'b'), authority(2, AT));
    let publication = ImageUpdatePublication {
        dispatch: &batch,
        receipt_sha256: "receipt",
        custody: &(),
        credential: &credential,
        rollback: None,
    };
    let calls = ImageUpdateReopenCalls {
        companions: unread(),
        status: unrecorded(),
        stage_pause: |_, _, _| unwritten("no Pause is admitted"),
        wake: |_| unwritten("nobody is woken"),
    };
    let reopened = store
        .core
        .publish_image_update_reopen(
            &store,
            &ctx,
            publication,
            |_| unwritten("no Sandbox was read"),
            &READS,
            &calls,
        )
        .await;
    assert!(matches!(reopened, Err(SandboxStoreError::Unavailable(_))));
}

#[test]
fn each_leg_reopens_in_its_own_phase() {
    let kind = MajorOpKind::UpdateSandboxImage;
    for (phase, rolled_back) in [(Executing, false), (FencingRollback, true)] {
        assert!(update_reopens(kind, phase, rolled_back));
        assert!(!update_reopens(kind, phase, !rolled_back));
        let other = MajorOpKind::ReviveSandbox;
        assert!(!update_reopens(other, phase, rolled_back));
    }
}

#[test]
fn a_continued_pause_confirms_its_update() {
    assert!(looks_for_continued_pause(&Confirmed::StaleFence));
    assert!(!looks_for_continued_pause(&Confirmed::Superseded));
    assert_eq!(continued_pause(Some(doc! {})), Confirmed::Replayed(()));
    assert_eq!(continued_pause(None::<Document>), Confirmed::StaleFence);
}

#[test]
fn only_its_own_row_records_the_original() {
    assert!(anchor_is_recorded(1));
    assert!(!anchor_is_recorded(0));
    assert!(!anchor_is_recorded(2));
}

#[test]
fn an_answer_covers_every_agent_and_deletion() {
    assert!(answer_is_complete(2, 2, || true));
    assert!(!answer_is_complete(2, 2, || false));
    for answered in [1, 3] {
        assert!(!answer_is_complete(answered, 2, || unwritten("unread")));
    }
}

#[test]
fn only_the_original_runtime_stays_suspended() {
    let judge = |suspended: &RuntimeBinding, generation| {
        require_suspended_original(suspended, &original(), (generation, 8))
    };
    // The original runs at generation 6 and its rollback at generation 8.
    assert!(judge(&original(), 6).is_ok());
    let mut returned = original();
    returned.provision_generation = Some(8);
    returned.boot_id = Some("another".into());
    assert!(judge(&returned, 8).is_ok());
    assert!(conflicts(judge(&returned, 6)));
    let changes: [fn(&mut RuntimeBinding); 2] = [
        |runtime| runtime.runtime_id = "another".into(),
        |runtime| runtime.runtime_version = "another".into(),
    ];
    for change in changes {
        let mut other = returned.clone();
        change(&mut other);
        assert!(conflicts(judge(&other, 8)));
    }
}

#[test]
fn a_paused_update_keeps_the_original_runtime() {
    let mut current = rotating(&update(FencingRollback));
    let source = current.lifecycle.home_recovery.as_mut().unwrap();
    let home = source.home_identity.clone();
    source.resume_pause = Some(SandboxRecoveryPause {
        notice: Some("notice".into()),
    });
    let next = done(paused_original(&current, original(), (6, 8), 0));
    assert_eq!(next.status, SandboxStatus::Paused);
    assert_eq!(next.updated_at, "1970-01-01T00:00:00Z");
    assert_eq!(next.revision, current.revision + 1);
    assert_eq!(next.runtime, None);
    assert_eq!(next.lifecycle.suspended_runtime, Some(Box::new(original())));
    assert_eq!(next.lifecycle.runtime_generation_high_water, 8);
    assert_eq!(next.lifecycle.paused_notice.as_deref(), Some("notice"));
    assert_eq!(next.lifecycle.home, current.lifecycle.home);
    let recovery = next.lifecycle.home_recovery.unwrap();
    assert_eq!(
        (recovery.home_identity, recovery.source_generation),
        (home, 6)
    );
    assert_eq!(recovery.resume_pause, None);
    // Without its Home there is nothing to return to.
    current.lifecycle.home = None;
    assert!(conflicts(paused_original(&current, original(), (6, 8), 0)));
}

#[test]
fn only_parked_agents_of_the_sandbox_reopen() {
    let (agent, _) = reopened(AgentStatus::Ready);
    let mut parent: Sandbox = super::retained_decisions::sandbox();
    parent.id = agent.sandbox_id.clone();
    parent.owner = agent.owner.clone();
    assert!(require_parked_agents(&parent, &[]).is_ok());
    assert!(require_parked_agents(&parent, &[agent.clone(), agent.clone()]).is_ok());
    let changes: [fn(&mut Agent); 3] = [
        |agent| agent.sandbox_id = SandboxId("another".into()),
        |agent| agent.owner = SubjectId("another".into()),
        |agent| agent.status = AgentStatus::Ready,
    ];
    for change in changes {
        let mut other = agent.clone();
        change(&mut other);
        assert!(conflicts(require_parked_agents(
            &parent,
            &[agent.clone(), other.clone()]
        )));
        let first = [other, agent.clone()];
        assert!(conflicts(require_parked_agents(&parent, &first)));
    }
}

#[test]
fn the_receipt_of_a_reopened_update_covers_its_companions() {
    let (agent, change) = reopened(AgentStatus::Ready);
    let removed = vec![RetainedDirectoryTombstone {
        home_identity: "home".into(),
        incarnation_id: "incarnation".into(),
        path: "/work/removed".into(),
    }];
    let changes = ImageUpdateReopenChanges {
        next: super::retained_decisions::sandbox(),
        agents: vec![change],
        attachments: BTreeMap::new(),
        tombstones: removed.clone(),
    };
    let attachments = BTreeMap::from([(agent.id.clone(), doc! {"boot_id": "started"})]);
    let outcomes: Vec<_> = changes
        .agents
        .iter()
        .map(|change| (&change.agent, change.expected_revision, &change.logs))
        .collect();
    assert_eq!(
        done(reopened_companions("batch", &changes, &attachments)),
        doc! {
            "dispatch_sha256": "batch",
            "agents": serialize_to_bson(&outcomes).unwrap(),
            "attachments": [{"agent_id": agent.id.as_str(), "runtime_attachment": {"boot_id": "started"}}],
            "tombstones": serialize_to_bson(&removed).unwrap(),
        }
    );
}
