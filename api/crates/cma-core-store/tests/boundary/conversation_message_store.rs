use cma_core_store::{
    conversation_checkpoint_storage::FIELD,
    conversation_message_store::{decode_snapshot, rules::*, snapshot_filter},
};
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent},
    AgentId,
};
use mongodb::bson::{doc, Document};

#[test]
fn checkpoint_and_snapshot_share_the_agent_lookup_key() {
    assert_eq!(
        snapshot_filter(&AgentId("agent-snapshot".into())),
        doc! {"_id": "agent-snapshot"},
    );
}

#[test]
fn missing_row_skips_both_decoders_and_agent_refusal_wins() {
    fn unexpected(_: &Document) -> Result<Agent, SandboxStoreError> {
        panic!("missing row reached the Agent decoder")
    }

    fn refuse_agent(_: &Document) -> Result<Agent, SandboxStoreError> {
        Err(SandboxStoreError::Conflict)
    }

    assert!(decode_snapshot(None, unexpected).unwrap().is_none());
    let invalid_checkpoint = doc! {FIELD: false};
    assert!(matches!(
        decode_snapshot(Some(&invalid_checkpoint), refuse_agent),
        Err(SandboxStoreError::Conflict),
    ));
}

#[test]
fn only_live_mutations_prepare_adoption() {
    assert_eq!(
        commit_plan(Publication::Live, true),
        CommitPlan {
            platform_lock: true,
            prepare_adoption: true,
            expect_agent_on_readback: true,
        }
    );
    assert_eq!(
        commit_plan(Publication::Live, false),
        CommitPlan {
            platform_lock: false,
            prepare_adoption: false,
            expect_agent_on_readback: true,
        }
    );
    assert_eq!(
        commit_plan(Publication::Capacity, true),
        CommitPlan {
            platform_lock: true,
            prepare_adoption: false,
            expect_agent_on_readback: true,
        }
    );
    assert_eq!(
        commit_plan(Publication::Other, true),
        CommitPlan {
            platform_lock: true,
            prepare_adoption: false,
            expect_agent_on_readback: false,
        }
    );
}
