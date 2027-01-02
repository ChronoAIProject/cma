//! An advisory observation alongside the runtime attachment, outside the Agent record.
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogKind, AgentStatus, RetainedChoiceWarning,
};
use layer3_adapter::RetainedChoiceRestore;
use mongodb::bson::{doc, Bson, Document};

use super::agent_control_transaction::restart::plan::PinnedRestartDispatch;
use super::agent_log_segments::transaction_scope::TransactionScope;
use super::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use super::agent_runtime_attachment::RuntimeAttachmentWitness;
use super::sandbox_mongo::{
    commit_transaction, record_bson, signed, CommitOutcome, MongoSandboxStore,
};
use super::transaction_terminal::{with_member_permit, GuardedTerminal};

mod rules;
use rules::ObservationOutcome;

pub(super) const FIELD: &str = "retained_choice_warning_v1";

// formal: no decision — Project the adapter outcome to its matching proof tag.
fn observation_outcome(result: RetainedChoiceRestore) -> ObservationOutcome {
    match result {
        RetainedChoiceRestore::NotAttempted => ObservationOutcome::NotAttempted,
        RetainedChoiceRestore::Applied => ObservationOutcome::Applied,
        RetainedChoiceRestore::ModelAndEffortRefused => ObservationOutcome::ModelAndEffortRefused,
        RetainedChoiceRestore::EffortRefused => ObservationOutcome::EffortRefused,
    }
}

// formal: core — Build the acknowledged BSON observation. | BSON projection | Use store::retained_choice_warning::rules::choice_attachment_result and store::retained_choice_warning::rules::choice_codec_result on the exact attachment fields and codecs. | store::retained_choice_warning::rules::choice_receipt_entry
fn observation(
    agent: &Agent,
    attachment: &Document,
    outcome: ObservationOutcome,
) -> Result<Option<Bson>, SandboxStoreError> {
    let Some((settings, warning)) =
        rules::choice_receipt_entry(agent.conversation.settings.as_ref(), outcome)
    else {
        return Ok(None);
    };
    Ok(Some(doc! {
        "runtime": rules::choice_attachment_result(attachment.get_str("runtime_id"), SandboxStoreError::Conflict)?,
        "provision_generation": rules::choice_attachment_result(attachment.get_i64("provision_generation"), SandboxStoreError::Conflict)?,
        "conversation": rules::choice_attachment_result(attachment.get_str("conversation_id"), SandboxStoreError::Conflict)?,
        "model": &settings.model,
        "effort": rules::choice_codec_result(record_bson(&settings.reasoning_effort))
            .map_err(|corrupt| SandboxStoreError::Corrupt(corrupt.0))?,
        "generation": rules::choice_attachment_result(attachment.get_i64("conversation_generation"), SandboxStoreError::Conflict)?,
        "boot": rules::choice_attachment_result(attachment.get_str("boot_id"), SandboxStoreError::Conflict)?,
        "operation": rules::choice_attachment_result(attachment.get_str("rt_op_id"), SandboxStoreError::Conflict)?,
        "fence": rules::choice_attachment_result(attachment.get_i64("authority_fence"), SandboxStoreError::Conflict)?,
        "agent_revision": rules::choice_codec_result(signed(agent.revision, "observation revision"))
            .map_err(|corrupt| SandboxStoreError::Corrupt(corrupt.0))?,
        "warning": warning,
    }.into()))
}

#[cfg(test)]
fn add_publication_fields(
    agent: &Agent,
    attachment: &Document,
    result: RetainedChoiceRestore,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    if let Some(value) = observation(agent, attachment, observation_outcome(result))? {
        fields.insert(FIELD, value);
    }
    Ok(())
}

impl MongoSandboxStore {
    // formal: blocked — Use the proved ordering with the decoded application and the original Mongo witness.
    pub(crate) async fn record_advisory_choice_restore(
        &self,
        attempt: &RuntimeAttachmentWitness,
        latest: &RuntimeAttachmentWitness,
        result: RetainedChoiceRestore,
        writer_published: bool,
    ) {
        let outcome = observation_outcome(result);
        if !rules::records_attempt(
            outcome,
            attempt.agent.revision,
            latest.retained_choice_application_revision,
            writer_published,
        ) {
            return;
        }
        // The original receipt also fences a confirmation racing this read.
        if let Err(error) = self.record_retained_choice_restore(attempt, outcome).await {
            tracing::warn!(%error, "retained Agent settings observation could not be saved");
        }
    }

    // formal: blocked — Confirm the exact newly published Restart attachment before recording its advisory result.
    pub(crate) async fn record_restart_choices(
        &self,
        before: &Agent,
        dispatch: &PinnedRestartDispatch,
        fence: u64,
        result: RetainedChoiceRestore,
    ) {
        if result == RetainedChoiceRestore::NotAttempted {
            return;
        }
        let Some(owner) = layer2_core::agent_ownership::execution_owner() else {
            return;
        };
        match self.read_runtime_attachment(&owner, None).await {
            Ok(Some(witness)) if matches_restart_receipt(&witness, before, dispatch, fence) => {
                self.record_advisory_choice_restore(&witness, &witness, result, true)
                    .await;
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "retained Agent settings observation could not read the Restart attachment")
            }
        }
    }

    // formal: blocked — Use the MongoDB owner fence and compare the entire observed Agent attachment in the write filter.
    // Compare the advisory receipt, so an intervening prompt can advance the
    // operation while an intervening settings confirmation supersedes this result.
    async fn record_retained_choice_restore(
        &self,
        witness: &RuntimeAttachmentWitness,
        outcome: ObservationOutcome,
    ) -> Result<(), SandboxStoreError> {
        let attachment = &witness.attachment;
        let scope = doc! {
            "runtime_id": &attachment.runtime_id,
            "provision_generation": signed(attachment.provision_generation, "provision generation")
                .map_err(SandboxStoreError::Corrupt)?,
            "conversation_id": &attachment.conversation_id,
            "boot_id": &attachment.boot_id,
            "rt_op_id": &attachment.rt_op_id,
            "authority_fence": signed(attachment.authority_fence, "attach fence")
                .map_err(SandboxStoreError::Corrupt)?,
            "conversation_generation": signed(attachment.conversation_generation, "conversation generation")
                .map_err(SandboxStoreError::Corrupt)?,
        };
        let Some(value) = observation(&witness.agent, &scope, outcome)? else {
            return Ok(());
        };
        if witness.retained_choice_observation.as_ref() == Some(&value) {
            return Ok(());
        }
        let previous_observation = match &witness.retained_choice_observation {
            Some(previous) => doc! {"$exists": true, "$eq": previous},
            None => doc! {"$exists": false},
        };
        let predicate = doc! {
            "_id": witness.agent.id.as_str(),
            "record.created_at": &witness.agent.created_at,
            "record.conversation.settings": record_bson(&witness.agent.conversation.settings)
                .map_err(SandboxStoreError::Corrupt)?,
            (FIELD): previous_observation,
            "record.conversation.runtime_generation": &scope["conversation_generation"],
            "runtime_attachment.runtime_id": &attachment.runtime_id,
            "runtime_attachment.provision_generation": &scope["provision_generation"],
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

// formal: no decision — Borrow the complete settings and carry both unit enum discriminants.
fn restart_settings(settings: &layer2_core::sandbox::AgentSettings) -> rules::RestartSettings<'_> {
    let layer2_core::sandbox::AgentSettings {
        model,
        reasoning_effort,
        permission_mode,
        system_prompt,
    } = settings;
    rules::RestartSettings {
        model,
        effort: *reasoning_effort as u8,
        permission: *permission_mode as u8,
        system_prompt: system_prompt.as_deref(),
    }
}

// formal: core — Feed the exact Mongo attachment and pinned Restart expectations to the rule. | rules::restart_receipt_matches
fn matches_restart_receipt(
    witness: &RuntimeAttachmentWitness,
    before: &Agent,
    dispatch: &PinnedRestartDispatch,
    fence: u64,
) -> bool {
    let attachment = &witness.attachment;
    let conversation: &str = dispatch.payload.agent.conversation_id.0.as_ref();
    rules::restart_receipt_matches(
        rules::RestartIdentity {
            agent: witness.agent.id.as_str(),
            created_at: &witness.agent.created_at,
            settings: witness
                .agent
                .conversation
                .settings
                .as_ref()
                .map(restart_settings),
            boot: &attachment.boot_id,
            provision_generation: attachment.provision_generation,
            operation: &attachment.rt_op_id,
            conversation: &attachment.conversation_id,
            authority_fence: attachment.authority_fence,
        },
        rules::RestartIdentity {
            agent: before.id.as_str(),
            created_at: &before.created_at,
            settings: before.conversation.settings.as_ref().map(restart_settings),
            boot: &dispatch.provenance.runtime.boot_id,
            provision_generation: dispatch.provenance.runtime.generation,
            operation: &dispatch.payload.rt_op_id,
            conversation,
            authority_fence: fence,
        },
        before.conversation.runtime_generation,
        attachment.conversation_generation,
        witness.retained_choice_application_revision,
    )
}

/// Only expose the warning for the authorized snapshot's incarnation and choices.
// formal: blocked — Query the authorized Mongo snapshot and project its typed observation.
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

// formal: core — Project only a current retained choice warning. | store::retained_choice_warning::rules::choice_warning
fn project(row: &Document, agent: &Agent) -> Option<RetainedChoiceWarning> {
    rules::choice_warning(current_observation(row, agent)).map(|warning| match warning {
        rules::ChoiceWarning::ModelAndEffort => RetainedChoiceWarning::ModelAndEffort,
        rules::ChoiceWarning::Effort => RetainedChoiceWarning::Effort,
    })
}

// formal: core — Read the exact revision only from an applied, current receipt. | BSON projection | Use store::retained_choice_warning::rules::choice_advisory_read on the candidate revision. | store::retained_choice_warning::rules::applied_revision_from_receipt
pub(super) fn applied_revision(row: &Document, agent: &Agent) -> Option<u64> {
    let tag = current_observation(row, agent);
    let revision = rules::choice_advisory_read(
        row.get_document(FIELD)
            .and_then(|receipt| receipt.get_i64("agent_revision")),
    );
    rules::applied_revision_from_receipt(tag, revision)
}

// formal: core — Qualify the exact attachment and choices. | BSON projection | Use store::retained_choice_warning::rules::choice_advisory_read on the raw fields in read order. | store::retained_choice_warning::rules::matches_observation
fn current_observation<'a>(row: &'a Document, agent: &Agent) -> Option<&'a str> {
    use rules::{choice_advisory_read, matches_observation, ChoiceIdentity};

    let warning = choice_advisory_read(row.get_document(FIELD))?;
    let settings = agent.conversation.settings.as_ref()?;
    let attachment = choice_advisory_read(row.get_document("runtime_attachment"))?;
    let saved = ChoiceIdentity {
        runtime: choice_advisory_read(warning.get_str("runtime"))?,
        provision_generation: choice_advisory_read(warning.get_i64("provision_generation"))?,
        conversation: choice_advisory_read(warning.get_str("conversation"))?,
        boot: choice_advisory_read(warning.get_str("boot"))?,
        operation: choice_advisory_read(warning.get_str("operation"))?,
        fence: choice_advisory_read(warning.get_i64("fence"))?,
        generation: choice_advisory_read(warning.get_i64("generation"))?,
    };
    let live = ChoiceIdentity {
        runtime: choice_advisory_read(attachment.get_str("runtime_id"))?,
        provision_generation: choice_advisory_read(attachment.get_i64("provision_generation"))?,
        conversation: choice_advisory_read(attachment.get_str("conversation_id"))?,
        boot: choice_advisory_read(attachment.get_str("boot_id"))?,
        operation: choice_advisory_read(attachment.get_str("rt_op_id"))?,
        fence: choice_advisory_read(attachment.get_i64("authority_fence"))?,
        generation: choice_advisory_read(attachment.get_i64("conversation_generation"))?,
    };
    let effort = choice_advisory_read(record_bson(&settings.reasoning_effort))?;
    if !matches_observation(
        saved,
        live,
        (
            choice_advisory_read(warning.get_str("model"))?,
            choice_advisory_read(warning.get_str("effort"))?,
        ),
        (&settings.model, effort.as_str()?),
        agent.conversation.runtime_generation?,
    ) {
        return None;
    }
    choice_advisory_read(warning.get_str("warning"))
}

/// A confirmed user write supersedes the previous result for these attached choices.
// formal: core — Apply the update selected for an observed choice delivery. | BSON projection | Use store::retained_choice_warning::rules::choice_confirmation and store::retained_choice_warning::rules::confirms_choice_batch on the actual log, and store::retained_choice_warning::rules::choice_advisory_read on the stored receipt. | store::retained_choice_warning::rules::confirmation_update
pub(super) fn record_confirmation(
    logs: &[AgentLogKind],
    row: &Document,
    agent: &Agent,
    fields: &mut Document,
) {
    let mut deliveries = Vec::new();
    for log in logs {
        if let AgentLogKind::OperationDeliveryChanged {
            operation, state, ..
        } = log
        {
            deliveries.push(rules::choice_confirmation(*operation, *state));
        }
    }
    let confirmed = rules::confirms_choice_batch(&deliveries);
    let current = if confirmed {
        rules::choice_advisory_read(row.get_document("runtime_attachment")).and_then(|attachment| {
            rules::choice_advisory_read(observation(agent, attachment, ObservationOutcome::Applied))
                .flatten()
        })
    } else {
        None
    };
    match rules::confirmation_update(confirmed, current) {
        rules::ConfirmationUpdate::NoOp => {}
        rules::ConfirmationUpdate::Write { receipt } => {
            fields.insert(FIELD, receipt);
        }
        rules::ConfirmationUpdate::ClearNull => {
            fields.insert(FIELD, Bson::Null);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::{
        profiles::{PermissionLevel, ThinkingEffort},
        sandbox::{AgentOperationDelivery, AgentOperationKind, AgentSettings},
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
            "runtime_id": "fixture-runtime", "conversation_id": "fixture-conversation", "provision_generation": 3_i64,
            "boot_id": "fixture-boot", "rt_op_id": "fixture-operation",
            "authority_fence": 2_i64, "conversation_generation": 4_i64,
        };
        let mut row = doc! { "runtime_attachment": &attachment };
        assert_eq!(applied_revision(&row, &agent), None);
        add_publication_fields(
            &agent,
            &attachment,
            RetainedChoiceRestore::Applied,
            &mut row,
        )
        .unwrap();
        assert_eq!(applied_revision(&row, &agent), Some(agent.revision));
        assert_eq!(project(&row, &agent), None);
        for rejected in [Bson::Int64(-1), Bson::Int32(1), Bson::Null] {
            let mut malformed = row.clone();
            malformed
                .get_document_mut(FIELD)
                .unwrap()
                .insert("agent_revision", rejected);
            assert_eq!(applied_revision(&malformed, &agent), None);
        }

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
        record_confirmation(
            &[AgentLogKind::OperationDeliveryChanged {
                operation_sequence: 7,
                operation: AgentOperationKind::UpdateSettings,
                state: AgentOperationDelivery::PreWriteFailed,
            }],
            &doc! { "runtime_attachment": &attachment },
            &agent,
            &mut row,
        );
        assert_eq!(
            project(&row, &agent),
            Some(RetainedChoiceWarning::ModelAndEffort)
        );
        record_confirmation(
            &[AgentLogKind::OperationDeliveryChanged {
                operation_sequence: 8,
                operation: AgentOperationKind::UpdateSettings,
                state: AgentOperationDelivery::ExecutionObserved,
            }],
            &doc! { "runtime_attachment": &attachment },
            &agent,
            &mut row,
        );
        assert_eq!(project(&row, &agent), None);
        assert_eq!(applied_revision(&row, &agent), Some(agent.revision));
        assert_eq!(applied_revision(&row, &changed), None);
        row.insert(
            "runtime_attachment",
            replaced.get_document("runtime_attachment").unwrap(),
        );
        assert_eq!(applied_revision(&row, &agent), None);
    }

    #[test]
    fn retained_choice_receipt_distinguishes_conflict_corruption_and_legacy_absence() {
        let mut agent = super::super::agent_log_segments::mongo_tests::fixtures::agent();
        let mut attachment = doc! {
            "runtime_id": "fixture-runtime", "conversation_id": "fixture-conversation",
            "provision_generation": 3_i64, "boot_id": "fixture-boot",
            "rt_op_id": "fixture-operation", "authority_fence": 2_i64,
            "conversation_generation": 4_i64,
        };
        assert!(
            observation(&agent, &attachment, ObservationOutcome::Applied)
                .unwrap()
                .is_none()
        );
        agent.conversation.settings = Some(AgentSettings {
            model: "saved-model".into(),
            reasoning_effort: ThinkingEffort::High,
            permission_mode: PermissionLevel::Guarded,
            system_prompt: None,
        });
        agent.conversation.runtime_generation = Some(4);
        agent.revision = u64::MAX;
        assert!(matches!(
            observation(&agent, &attachment, ObservationOutcome::Applied),
            Err(SandboxStoreError::Corrupt(detail)) if detail.contains("observation revision")
        ));
        attachment.insert("boot_id", Bson::Null);
        assert!(matches!(
            observation(&agent, &attachment, ObservationOutcome::Applied),
            Err(SandboxStoreError::Conflict)
        ));
        assert!(
            observation(&agent, &attachment, ObservationOutcome::NotAttempted)
                .unwrap()
                .is_none()
        );

        agent.revision = 8;
        attachment.insert("boot_id", "fixture-boot");
        let receipt = observation(&agent, &attachment, ObservationOutcome::EffortRefused)
            .unwrap()
            .unwrap();
        let mut row = doc! { (FIELD): receipt, "runtime_attachment": attachment };
        assert_eq!(project(&row, &agent), Some(RetainedChoiceWarning::Effort));
        row.get_document_mut(FIELD)
            .unwrap()
            .insert("warning", "legacy-tag");
        assert_eq!(current_observation(&row, &agent), Some("legacy-tag"));
        assert_eq!(project(&row, &agent), None);
        row.get_document_mut("runtime_attachment")
            .unwrap()
            .insert("rt_op_id", Bson::Null);
        assert_eq!(current_observation(&row, &agent), None);
        assert_eq!(applied_revision(&row, &agent), None);
    }

    #[test]
    fn retained_choice_restart_receipt_exact() {
        let identity = |fence, prompt| rules::RestartIdentity {
            agent: "test-agent",
            created_at: "test-creation",
            settings: Some(rules::RestartSettings {
                model: "test-model",
                effort: 3,
                permission: 1,
                system_prompt: prompt,
            }),
            boot: "test-boot",
            provision_generation: 3,
            operation: "test-operation",
            conversation: "test-conversation",
            authority_fence: fence,
        };
        let matches = |seen, expected, before, after, applied| {
            rules::restart_receipt_matches(seen, expected, before, after, applied)
        };
        assert!(matches(
            identity(9, None),
            identity(9, None),
            Some(u64::MAX - 1),
            u64::MAX,
            None
        ));
        assert!(!matches(
            identity(9, None),
            identity(9, None),
            Some(u64::MAX),
            0,
            None
        ));
        assert!(!matches(
            identity(9, None),
            identity(9, None),
            None,
            0,
            None
        ));
        assert!(!matches(
            identity(8, None),
            identity(9, None),
            Some(3),
            4,
            None
        ));
        assert!(!matches(
            identity(9, Some("")),
            identity(9, None),
            Some(3),
            4,
            None
        ));
        assert!(!matches(
            identity(9, None),
            identity(9, None),
            Some(3),
            4,
            Some(0)
        ));
    }

    #[test]
    fn retained_choice_confirmation_preserves_noop_write_and_explicit_null() {
        let mut agent = super::super::agent_log_segments::mongo_tests::fixtures::agent();
        agent.conversation.settings = Some(AgentSettings {
            model: "saved-model".into(),
            reasoning_effort: ThinkingEffort::High,
            permission_mode: PermissionLevel::Guarded,
            system_prompt: None,
        });
        let delivery =
            |operation_sequence, operation, state| AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation,
                state,
            };
        let pending = delivery(
            1,
            AgentOperationKind::UpdateSettings,
            AgentOperationDelivery::PreWriteFailed,
        );
        let applied = delivery(
            2,
            AgentOperationKind::RefreshContext,
            AgentOperationDelivery::ExecutionObserved,
        );
        let mut fields = doc! { (FIELD): "previous", "unchanged": true };
        record_confirmation(&[], &Document::new(), &agent, &mut fields);
        record_confirmation(
            std::slice::from_ref(&pending),
            &Document::new(),
            &agent,
            &mut fields,
        );
        let other = delivery(
            3,
            AgentOperationKind::SendMessage,
            AgentOperationDelivery::ExecutionObserved,
        );
        let written = delivery(
            4,
            AgentOperationKind::UpdateSettings,
            AgentOperationDelivery::WriteConfirmed,
        );
        record_confirmation(&[other, written], &Document::new(), &agent, &mut fields);
        assert_eq!(fields.get_str(FIELD).unwrap(), "previous");
        let attachment = doc! {
            "runtime_id": "fixture-runtime", "conversation_id": "fixture-conversation",
            "provision_generation": 3_i64, "boot_id": "fixture-boot", "rt_op_id": "fixture-operation",
            "authority_fence": 2_i64, "conversation_generation": 4_i64,
        };
        record_confirmation(
            &[pending, applied.clone()],
            &doc! { "runtime_attachment": attachment },
            &agent,
            &mut fields,
        );
        let receipt = fields.get_document(FIELD).unwrap();
        assert_eq!(receipt.get_str("warning").unwrap(), "applied");
        assert_eq!(receipt.get_str("model").unwrap(), "saved-model");
        assert_eq!(
            receipt.get_i64("agent_revision").unwrap(),
            agent.revision as i64
        );
        record_confirmation(&[applied], &Document::new(), &agent, &mut fields);
        assert_eq!(fields.get(FIELD), Some(&Bson::Null));
        assert!(fields.get_bool("unchanged").unwrap());
    }
}
