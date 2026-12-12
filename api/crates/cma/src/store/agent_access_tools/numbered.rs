use super::*;
use crate::store::{
    agent_control_transaction::restart::plan::{
        PinnedRestartDispatch, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
    },
    agent_runtime_attachment::{self, FIELD as RUNTIME_ATTACHMENT},
    agent_tool_open::{self, OpenIdentity, OpenPublication},
};
use layer2_core::resource_access::ResourceLineage;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::AgentProvenanceSnapshot;
use layer2_core::sandbox::AgentStatus;
use layer3_adapter::wire::v4::MutationProvenance;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NumberedOpen {
    pub(super) payload_sha256: String,
    pub(super) provenance: MutationProvenance,
}

impl From<&NumberedAccessToolOpen<'_>> for NumberedOpen {
    fn from(open: &NumberedAccessToolOpen<'_>) -> Self {
        Self {
            payload_sha256: open.payload_sha256.into(),
            provenance: open.provenance.clone(),
        }
    }
}

impl NumberedOpen {
    pub(super) fn sandbox_id(&self) -> Option<layer2_core::SandboxId> {
        let id = &self.provenance.runtime.sandbox_id;
        (!id.is_empty()).then(|| layer2_core::SandboxId(id.clone()))
    }
}

impl MongoAgentAccessToolSource {
    pub(super) async fn numbered_publication(
        &self,
        lineage: &ResourceLineage,
        request: &AgentOpenRequest,
        (fence, numbered, confirmed): (u64, &NumberedOpen, Option<&str>),
        session: &mut ClientSession,
    ) -> Result<Option<OpenPublication>> {
        self.numbered_publication_mode(
            lineage,
            request,
            (fence, numbered, confirmed),
            session,
            false,
        )
        .await
    }

    pub(super) async fn numbered_setup_publication(
        &self,
        lineage: &ResourceLineage,
        request: &AgentOpenRequest,
        (fence, numbered, confirmed): (u64, &NumberedOpen, Option<&str>),
        session: &mut ClientSession,
    ) -> Result<Option<OpenPublication>> {
        self.numbered_publication_mode(
            lineage,
            request,
            (fence, numbered, confirmed),
            session,
            true,
        )
        .await
    }

    async fn numbered_publication_mode(
        &self,
        lineage: &ResourceLineage,
        request: &AgentOpenRequest,
        (fence, numbered, confirmed): (u64, &NumberedOpen, Option<&str>),
        session: &mut ClientSession,
        setup_discovery: bool,
    ) -> Result<Option<OpenPublication>> {
        let agent = lineage.agent.as_ref().ok_or(Error::Refused)?;
        let tree = lineage.worktree.as_ref().ok_or(Error::Refused)?;
        if request.options != crate::sandbox::runtime_options(agent, &lineage.sandbox, tree)
            || !request.has_valid_sha256()
        {
            return Err(Error::Refused);
        }
        let conversation = if agent.status == AgentStatus::Starting {
            request.resume_conversation.as_deref()
        } else {
            request.resume_conversation.as_deref().or(confirmed)
        };
        let identity = OpenIdentity {
            effect_id: &request.operation_id,
            request_sha256: &numbered.payload_sha256,
            provenance: &numbered.provenance,
            conversation_id: conversation,
            write_fence: fence,
        };
        let verified = if setup_discovery {
            agent_tool_open::read_verified_setup(&self.store, session, lineage, &identity).await
        } else {
            agent_tool_open::read_verified(&self.store, session, lineage, &identity).await
        };
        verified.map_err(|error| match error {
            layer2_core::sandbox::store::SandboxStoreError::Corrupt(_) => Error::Refused,
            _ => Error::Unavailable,
        })
    }

    pub(in crate::store) fn is_restart_attachment(request: &AgentOpenRequest) -> bool {
        request.resume_conversation.is_some()
            && layer3_adapter::AgentProcessAction::Open
                .incarnation(request.options.slot.as_str(), &request.operation_id)
                != Some(1)
    }

    /// Reports whether the Open used a settled Sandbox reopen attachment.
    pub(super) async fn verify_open_in(
        &self,
        snapshot: &AgentProvenanceSnapshot,
        request: &AgentOpenRequest,
        fence: u64,
        previous: Option<&OpenRecord>,
        session: &mut ClientSession,
    ) -> Result<bool> {
        if !Self::is_restart_attachment(request) {
            validation::request(snapshot, request, fence)?;
            return Ok(false);
        }
        let lineage = &snapshot.resource.lineage;
        if Self::restart_attachment_in(&self.store, session, lineage, request, fence)
            .await?
            .is_some()
        {
            return Ok(false);
        }
        // A busy conversation can reattach its confirmed binding, but only
        // an idle Agent may establish a binding on the reopened runtime.
        let confirmed = previous.is_some_and(|record| {
            record.numbered.is_none()
                && record.fence == fence
                && record.request == *request
                && record.conversation == request.resume_conversation
        });
        let idle = lineage.agent.as_ref().is_some_and(|agent| {
            agent.status == AgentStatus::Ready && agent.conversation.active_turn.is_none()
        });
        if (idle || confirmed)
            && self
                .reopened_attachment_in(lineage, request, fence, session)
                .await?
        {
            self.require_owner_available(&lineage.sandbox.owner).await?;
            return Ok(true);
        }
        Err(Error::Refused)
    }

    pub(super) async fn reopened_attachment_in(
        &self,
        lineage: &ResourceLineage,
        request: &AgentOpenRequest,
        attachment_fence: u64,
        session: &mut ClientSession,
    ) -> Result<bool> {
        let (Some(agent), Some(conversation)) = (
            lineage.agent.as_ref(),
            request.resume_conversation.as_deref(),
        ) else {
            return Ok(false);
        };
        if !matches!(
            agent.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        ) || !agent_tool_open::matches_options(lineage, request)
        {
            return Ok(false);
        }
        // Sandbox reopen publishes its batch receipt alongside the settled
        // child. The two operation fences belong to different resources.
        let Some(row) = self
            .store
            .agents
            .find_one(doc! {
                "_id": agent.id.as_str(),
                "op_lease.op_kind": {"$in": ["pause_sandbox", "revive_sandbox", "update_sandbox_image"]},
            })
            .projection(doc! {RUNTIME_ATTACHMENT: 1, "op_lease": 1})
            .session(&mut *session)
            .await?
        else {
            return Ok(false);
        };
        let Some(lease) = row.get("op_lease").cloned() else {
            return Ok(false);
        };
        let lease: ActiveOpLease =
            mongodb::bson::deserialize_from_bson(lease).map_err(|_| Error::Refused)?;
        if !agent_tool_open::settled_initial_fence(agent, lease.op_fence) {
            return Ok(false);
        }
        let Some(value) = row.get(RUNTIME_ATTACHMENT) else {
            return Ok(false);
        };
        let document = value.as_document().ok_or(Error::Refused)?;
        let attachment = agent_runtime_attachment::decode(document).map_err(|_| Error::Refused)?;
        Ok(attachment.matches_runtime(&lineage.sandbox)
            && attachment.rt_op_id == request.operation_id
            && attachment.authority_fence == attachment_fence
            && attachment.conversation_id == conversation
            && agent.conversation.runtime_generation == Some(attachment.conversation_generation))
    }

    pub(super) async fn restart_attachment_in(
        store: &MongoSandboxStore,
        session: &mut ClientSession,
        lineage: &ResourceLineage,
        request: &AgentOpenRequest,
        fence: u64,
    ) -> Result<Option<OpenPublication>> {
        let Some(agent) = lineage.agent.as_ref() else {
            return Ok(None);
        };
        let Some(row) = store
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .projection(doc! {PINNED_RESTART_DISPATCH: 1, SETTLED_RESTART_DISPATCH: 1})
            .session(&mut *session)
            .await?
        else {
            return Ok(None);
        };
        for field in [PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH] {
            let Some(value) = row.get(field) else {
                continue;
            };
            let dispatch: PinnedRestartDispatch =
                mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| Error::Refused)?;
            if dispatch.attachment != *request || dispatch.write_fence != fence {
                continue;
            }
            return agent_tool_open::read_verified(
                store,
                session,
                lineage,
                &OpenIdentity {
                    effect_id: &dispatch.payload.rt_op_id,
                    request_sha256: &dispatch.payload_sha256,
                    provenance: &dispatch.provenance,
                    conversation_id: request.resume_conversation.as_deref(),
                    write_fence: fence,
                },
            )
            .await
            .map_err(|_| Error::Unavailable);
        }
        Ok(None)
    }
}
