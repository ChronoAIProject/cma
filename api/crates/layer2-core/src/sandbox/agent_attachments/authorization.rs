use super::*;
use crate::resource_access::{AccessError, AccessPurpose, ResourceActor, ShareMode};
use cma_conversation_domain::allows_attachment_upload;
use std::time::SystemTime;

impl AgentAttachmentService {
    /// Reuse the upload policy before routing or receiving an attachment body.
    pub async fn authorize_runtime_upload(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        agent_id: &AgentId,
    ) -> Result<(), AttachmentError> {
        let authorized = self
            .authorize_upload(&context.caller, Some(context), credential, agent_id)
            .await?;
        self.access
            .current_read_snapshot(
                &authorized,
                &ResourceTarget::Agent {
                    agent_id: agent_id.clone(),
                },
                ResourceCapability::OperateAgent,
            )
            .await?;
        Ok(())
    }

    // formal: blocked — Preserve context and access refusals before attachment write admission. | async | The service obtains caller and snapshot evidence across awaits before calling the separately proved rules. | attachment_authority_keeps_context_refusals_ahead_of_home_write_authority
    pub(super) async fn authorize_upload(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
    ) -> Result<AuthorizedResource, AttachmentError> {
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let authorized = if let Some(context) = context {
            if caller != &context.caller
                || !context.validate_principal()
                || !matches!(&context.actor, ResourceActor::Human { subject } | ResourceActor::Api { subject, delegation_id: None } if subject == &caller.subject)
            {
                return Err(ResourceAccessError::from(AccessError::NotFound).into());
            }
            self.access
                .authorize(
                    context,
                    credential,
                    &target,
                    ResourceCapability::OperateAgent,
                    AccessPurpose::Mutation {
                        started_at: SystemTime::now(),
                    },
                )
                .await?
        } else {
            self.access
                .authorize_personal(caller, &target, ResourceCapability::OperateAgent)
                .await?
        };
        let owns_home = authorized
            .decision
            .allows(ResourceCapability::ManageSharing);
        let selected_revisions = &authorized.decision.share_revisions;
        let allowed = allows_attachment_upload(owns_home, &[], &[])
            || authorized.snapshot.shares.iter().any(|share| {
                let view_write = share.mode == ShareMode::ViewWrite;
                if !view_write {
                    return false;
                }
                // Borrow the exact selected revision before reading recipients.
                let Some((id, revision)) = selected_revisions
                    .iter()
                    .find(|(id, revision)| id == &share.id && *revision == share.revision)
                else {
                    return false;
                };
                let accepted_link = share
                    .link
                    .as_ref()
                    .is_some_and(|link| link.accepted_subjects.contains(&caller.subject));
                allows_attachment_upload(
                    false,
                    &[(view_write, share.id.as_str(), share.revision, accepted_link)],
                    &[(id.as_str(), *revision)],
                )
            });
        if !allowed {
            return Err(ResourceAccessError::Access(AccessError::Forbidden).into());
        }
        Ok(authorized)
    }
}
