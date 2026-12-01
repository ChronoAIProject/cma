use super::*;
use crate::store::agent_tool_open::{self, OpenIdentity, OpenPublication};
use layer2_core::resource_access::ResourceLineage;
use layer2_core::sandbox::AgentStatus;
use layer3_adapter::wire::v4::MutationProvenance;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NumberedOpen {
    payload_sha256: String,
    provenance: MutationProvenance,
}

impl From<&NumberedAccessToolOpen<'_>> for NumberedOpen {
    fn from(open: &NumberedAccessToolOpen<'_>) -> Self {
        Self {
            payload_sha256: open.payload_sha256.into(),
            provenance: open.provenance.clone(),
        }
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
        agent_tool_open::read_verified(
            &self.store,
            session,
            lineage,
            &OpenIdentity {
                effect_id: &request.operation_id,
                request_sha256: &numbered.payload_sha256,
                provenance: &numbered.provenance,
                conversation_id: conversation,
                write_fence: fence,
            },
        )
        .await
        .map_err(|error| match error {
            layer2_core::sandbox::store::SandboxStoreError::Corrupt(_) => Error::Refused,
            _ => Error::Unavailable,
        })
    }
}
