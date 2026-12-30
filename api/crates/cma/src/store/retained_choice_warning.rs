//! An advisory observation alongside the runtime attachment, outside the Agent record.
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
    AgentStatus, RetainedChoiceWarning,
};
use layer3_adapter::RetainedChoiceRestore;
use mongodb::bson::{doc, Bson, Document};

use super::agent_log_segments::transaction_scope::TransactionScope;
use super::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use super::agent_runtime_attachment::RuntimeAttachmentWitness;
use super::sandbox_mongo::{
    commit_transaction, record_bson, signed, CommitOutcome, MongoSandboxStore,
};
use super::transaction_terminal::{with_member_permit, GuardedTerminal};

pub(super) const FIELD: &str = "retained_choice_warning_v1";

fn observation(
    agent: &Agent,
    attachment: &Document,
    result: RetainedChoiceRestore,
) -> Result<Option<Bson>, SandboxStoreError> {
    let warning = match result {
        RetainedChoiceRestore::NotAttempted => return Ok(None),
        RetainedChoiceRestore::Applied => return Ok(Some(Bson::Null)),
        RetainedChoiceRestore::ModelAndEffortRefused => "model_and_effort",
        RetainedChoiceRestore::EffortRefused => "effort",
    };
    let Some(settings) = agent.conversation.settings.as_ref() else {
        return Ok(None);
    };
    Ok(Some(doc! {
        "model": &settings.model,
        "effort": record_bson(&settings.reasoning_effort).map_err(SandboxStoreError::Corrupt)?,
        "generation": attachment.get_i64("conversation_generation")
            .map_err(|_| SandboxStoreError::Conflict)?,
        "boot": attachment.get_str("boot_id").map_err(|_| SandboxStoreError::Conflict)?,
        "operation": attachment.get_str("rt_op_id").map_err(|_| SandboxStoreError::Conflict)?,
        "fence": attachment.get_i64("authority_fence").map_err(|_| SandboxStoreError::Conflict)?,
        "warning": warning,
    }.into()))
}

pub(super) fn add_publication_fields(
    agent: &Agent,
    attachment: &Document,
    result: RetainedChoiceRestore,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    if let Some(value) = observation(agent, attachment, result)? {
        fields.insert(FIELD, value);
    }
    Ok(())
}

impl MongoSandboxStore {
    // Match the persisted attachment used by the acknowledged writer. The
    // CAS keeps the current operation, desired settings and history intact.
    pub(crate) async fn record_retained_choice_restore(
        &self,
        witness: &RuntimeAttachmentWitness,
        result: RetainedChoiceRestore,
    ) -> Result<(), SandboxStoreError> {
        if result == RetainedChoiceRestore::NotAttempted
            || (result == RetainedChoiceRestore::Applied && !witness.has_retained_choice_warning)
        {
            return Ok(());
        }
        let attachment = &witness.attachment;
        let scope = doc! {
            "boot_id": &attachment.boot_id,
            "rt_op_id": &attachment.rt_op_id,
            "authority_fence": signed(attachment.authority_fence, "attach fence")
                .map_err(SandboxStoreError::Corrupt)?,
            "conversation_generation": signed(attachment.conversation_generation, "conversation generation")
                .map_err(SandboxStoreError::Corrupt)?,
        };
        let Some(value) = observation(&witness.agent, &scope, result)? else {
            return Ok(());
        };
        let predicate = doc! {
            "_id": witness.agent.id.as_str(),
            "record.created_at": &witness.agent.created_at,
            "record.conversation.settings": record_bson(&witness.agent.conversation.settings)
                .map_err(SandboxStoreError::Corrupt)?,
            "record.conversation.operation": record_bson(&witness.agent.conversation.operation)
                .map_err(SandboxStoreError::Corrupt)?,
            "record.conversation.runtime_generation": &scope["conversation_generation"],
            "runtime_attachment.runtime_id": &attachment.runtime_id,
            "runtime_attachment.boot_id": &scope["boot_id"],
            "runtime_attachment.rt_op_id": &scope["rt_op_id"],
            "runtime_attachment.authority_fence": &scope["authority_fence"],
            "runtime_attachment.conversation_id": &attachment.conversation_id,
            "runtime_attachment.conversation_generation": &scope["conversation_generation"],
        };
        let id = &witness.agent.id;
        let member = self.admitted_owner_member(id);
        let (mut session, admission) = self
            .open_admitted_session(
                member.as_deref(),
                store_deadline(),
                "retained_choice_warning",
            )
            .await
            .map_err(AdmittedOpenError::into_store)?;
        with_member_permit(admission, async {
            TransactionScope::start(&mut session)
                .await
                .map_err(super::mongo_request_unavailable)?;
            let write = async {
                self.fence_agent_effect_transaction(id, &mut session)
                    .await
                    .map_err(super::agent_ownership::FenceError::into_store)?;
                let result = self
                    .agents
                    .update_one(predicate, doc! { "$set": {(FIELD): value} })
                    .session(&mut session)
                    .await
                    .map_err(super::mongo_request_unavailable)?;
                if result.matched_count == 1 {
                    Ok(())
                } else {
                    Err(SandboxStoreError::Conflict)
                }
            }
            .await;
            if let Err(error) = write {
                session
                    .abort_guarded()
                    .await
                    .map_err(super::mongo_request_unavailable)?;
                return Err(error);
            }
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(()),
                CommitOutcome::Retry(error)
                | CommitOutcome::Unknown(error)
                | CommitOutcome::Failed(error) => Err(super::mongo_request_unavailable(error)),
            }
        })
        .await
    }
}

/// Only expose the warning for the authorized snapshot's incarnation and choices.
pub(super) async fn read(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> Result<Option<RetainedChoiceWarning>, SandboxStoreError> {
    if agent.conversation.settings.is_none()
        || agent.settings_pending()
        || !matches!(
            agent.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        )
    {
        return Ok(None);
    }
    let revision =
        signed(agent.revision, "settings revision").map_err(SandboxStoreError::Corrupt)?;
    let row = store
        .agents
        .find_one(doc! {
            "_id": agent.id.as_str(), "owner": agent.owner.as_str(), "revision": revision,
            "record.created_at": &agent.created_at, FIELD: {"$type": "object"},
        })
        .projection(doc! { FIELD: 1, "runtime_attachment": 1 })
        .await
        .map_err(super::mongo_request_unavailable)?;
    Ok(row.as_ref().and_then(|row| project(row, agent)))
}

fn project(row: &Document, agent: &Agent) -> Option<RetainedChoiceWarning> {
    let warning = row.get_document(FIELD).ok()?;
    let settings = agent.conversation.settings.as_ref()?;
    let attachment = row.get_document("runtime_attachment").ok()?;
    if warning.get_str("model").ok()? != settings.model
        || warning.get("effort")? != &record_bson(&settings.reasoning_effort).ok()?
        || warning.get_str("boot").ok()? != attachment.get_str("boot_id").ok()?
        || warning.get_str("operation").ok()? != attachment.get_str("rt_op_id").ok()?
        || warning.get_i64("fence").ok()? != attachment.get_i64("authority_fence").ok()?
        || warning.get_i64("generation").ok()?
            != attachment.get_i64("conversation_generation").ok()?
        || u64::try_from(warning.get_i64("generation").ok()?).ok()?
            != agent.conversation.runtime_generation?
    {
        return None;
    }
    match warning.get_str("warning").ok()? {
        "model_and_effort" => Some(RetainedChoiceWarning::ModelAndEffort),
        "effort" => Some(RetainedChoiceWarning::Effort),
        _ => None,
    }
}

/// A confirmed user write supersedes an advisory publication for this session.
pub(super) fn clear_after_confirmation(logs: &[AgentLogKind], fields: &mut Document) {
    if logs.iter().any(|log| {
        matches!(
            log,
            AgentLogKind::OperationDeliveryChanged {
                operation: AgentOperationKind::UpdateSettings | AgentOperationKind::RefreshContext,
                state: AgentOperationDelivery::ExecutionObserved,
                ..
            }
        )
    }) {
        fields.insert(FIELD, Bson::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::{
        profiles::{PermissionLevel, ThinkingEffort},
        sandbox::AgentSettings,
    };

    #[test]
    fn retained_choice_warning_is_current_only_for_the_recorded_model_and_attachment() {
        let mut agent = super::super::agent_log_segments::mongo_tests::fixtures::agent();
        agent.conversation.runtime_generation = Some(4);
        agent.conversation.settings = Some(AgentSettings {
            model: "saved-model".into(),
            reasoning_effort: ThinkingEffort::High,
            permission_mode: PermissionLevel::Guarded,
            system_prompt: None,
        });
        let attachment = doc! {
            "boot_id": "fixture-boot", "rt_op_id": "fixture-operation",
            "authority_fence": 2_i64, "conversation_generation": 4_i64,
        };
        let mut row = doc! { "runtime_attachment": &attachment };
        add_publication_fields(
            &agent,
            &attachment,
            RetainedChoiceRestore::ModelAndEffortRefused,
            &mut row,
        )
        .unwrap();
        assert_eq!(
            project(&row, &agent),
            Some(RetainedChoiceWarning::ModelAndEffort)
        );
        let mut replaced = row.clone();
        replaced
            .get_document_mut("runtime_attachment")
            .unwrap()
            .insert("boot_id", "replacement");
        assert_eq!(project(&replaced, &agent), None);
        let mut changed = agent.clone();
        changed.conversation.settings.as_mut().unwrap().model = "new-model".into();
        assert_eq!(project(&row, &changed), None);
        add_publication_fields(
            &agent,
            &attachment,
            RetainedChoiceRestore::NotAttempted,
            &mut row,
        )
        .unwrap();
        assert_eq!(
            project(&row, &agent),
            Some(RetainedChoiceWarning::ModelAndEffort)
        );
        clear_after_confirmation(
            &[AgentLogKind::OperationDeliveryChanged {
                operation_sequence: 7,
                operation: AgentOperationKind::UpdateSettings,
                state: AgentOperationDelivery::PreWriteFailed,
            }],
            &mut row,
        );
        assert_eq!(
            project(&row, &agent),
            Some(RetainedChoiceWarning::ModelAndEffort)
        );
        clear_after_confirmation(
            &[AgentLogKind::OperationDeliveryChanged {
                operation_sequence: 8,
                operation: AgentOperationKind::UpdateSettings,
                state: AgentOperationDelivery::ExecutionObserved,
            }],
            &mut row,
        );
        assert_eq!(project(&row, &agent), None);
    }
}
