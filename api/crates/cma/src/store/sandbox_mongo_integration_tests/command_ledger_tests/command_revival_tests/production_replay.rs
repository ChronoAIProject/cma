use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AgentCommandAuditStore, CommandAuthorizationAudit};
use layer2_core::sandbox::store::{AgentLogStore, PageRequest, SandboxEventStore};
use layer2_core::sandbox::{AgentLogEntry, SandboxEvent};
use layer2_core::{AgentId, SandboxId};
use mongodb::bson::{doc, Document};

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

#[derive(Debug, PartialEq)]
struct Snapshot {
    parent: Document,
    agent: Document,
    command: Document,
    events: Vec<SandboxEvent>,
    log: Vec<AgentLogEntry>,
    audits: Vec<CommandAuthorizationAudit>,
}

impl Snapshot {
    async fn read(
        store: &MongoSandboxStore,
        sandbox_id: &SandboxId,
        agent_id: &AgentId,
        command_id: &AgentCommandId,
    ) -> Self {
        Self {
            parent: store
                .sandboxes
                .find_one(doc! {"_id": sandbox_id.as_str()})
                .await
                .unwrap()
                .unwrap(),
            agent: store
                .agents
                .find_one(doc! {"_id": agent_id.as_str()})
                .await
                .unwrap()
                .unwrap(),
            command: store
                .agent_commands
                .find_one(doc! {"_id": command_id.as_str()})
                .await
                .unwrap()
                .unwrap(),
            events: store.sandbox_events(sandbox_id, 0, 100).await.unwrap(),
            log: store.agent_log(agent_id, 0, 100).await.unwrap(),
            audits: store
                .command_authorization_audits(command_id, &PageRequest::new(20, None).unwrap())
                .await
                .unwrap()
                .items,
        }
    }
}

impl MongoSandboxStore {
    pub(crate) async fn assert_command_revive_terminal_replay(
        &self,
        claim: &OperationContext,
        old_claim: &OperationContext,
        agent_id: &AgentId,
        command_id: &AgentCommandId,
    ) {
        let reopened = MongoSandboxStore::open(&self.client, &self.sandboxes.namespace().db)
            .await
            .unwrap();
        let before = Snapshot::read(&reopened, &claim.sandbox_id, agent_id, command_id).await;
        // Resume binds a new receiver after the retry claim is read. Only
        // the bound owner may replay the terminal publication.
        let mut committed = claim.clone();
        let owner = before
            .parent
            .get_document("sandbox_receiver_owner")
            .unwrap();
        committed.owner_epoch = u64::try_from(owner.get_i64("epoch").unwrap()).unwrap();
        assert_eq!(committed.owner_epoch, claim.owner_epoch + 1);
        let dispatch = before
            .parent
            .get_document("op_revive_dispatch")
            .unwrap()
            .get_str("payload_sha256")
            .unwrap();
        let receipt = before.parent.get_str("op_revive_receipt_sha256").unwrap();
        assert_eq!(dispatch.len(), 64);
        let mut changed_receipt = receipt.to_owned();
        assert_eq!(receipt.len(), 64);
        let replacement = if receipt.starts_with('0') { "1" } else { "0" };
        changed_receipt.replace_range(..1, replacement);

        assert_eq!(old_claim.sandbox_id, claim.sandbox_id);
        assert_eq!(old_claim.lease.op_id, claim.lease.op_id);
        assert_eq!(old_claim.lease.op_fence + 1, claim.lease.op_fence);
        for (context, receipt, expected) in [
            (&committed, receipt, Confirmed::Replayed(())),
            (&committed, changed_receipt.as_str(), Confirmed::Superseded),
            (claim, receipt, Confirmed::Superseded),
            (old_claim, receipt, Confirmed::StaleFence),
        ] {
            assert_eq!(
                reopened
                    .publish_retained_revive(context, dispatch, receipt, None, |_| {
                        panic!("a terminal Revive replay or refusal must not rebuild the mutation")
                    })
                    .await
                    .unwrap(),
                expected
            );
            assert_eq!(
                Snapshot::read(&reopened, &claim.sandbox_id, agent_id, command_id).await,
                before,
                "durable state after {expected:?}"
            );
        }
    }
}
