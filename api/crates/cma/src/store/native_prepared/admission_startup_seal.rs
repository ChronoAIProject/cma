//! Seal the prepared Agent witnesses with the exact held startup command.
use super::{corrupt, domain, AdmissionError, MongoSandboxStore};
use layer2_core::sandbox::store::AgentAdmission;
use layer2_core::sandbox::SandboxStoreError;
use mongodb::{bson::doc, ClientSession};

impl MongoSandboxStore {
    pub(super) async fn seal_create_startup(
        &self,
        admission: &AgentAdmission,
        agent: &layer2_core::sandbox::Agent,
        command: Option<&layer2_core::sandbox::agent_io::AdmissionReceipt>,
        session: &mut ClientSession,
    ) -> Result<(), AdmissionError> {
        use crate::store::agent_admission::input_evidence;
        use crate::store::sandbox_mongo::record_bson;
        use cma_am_mongo_primitives::guarded::{GuardedWriteError, TransitionOutcome};
        let op_id = crate::store::agents::startup_operation_id(
            &admission.origin,
            &admission.owner,
            &admission.creation_key,
        );
        let mut hold = None;
        if let Some(command) = command {
            let key = format!("command:{}", command.envelope.command_id);
            let row = self
                .model_budget
                .find_one(doc! {"_id": &key})
                .session(&mut *session)
                .await
                .map_err(AdmissionError::Driver)?;
            if let Some(row) = row {
                let reservation = row.get_document("record").map_err(corrupt)?;
                if reservation.get_str("agent_id").ok() != Some(agent.id.as_str())
                    || reservation.get_str("owner").ok() != Some(agent.owner.as_str())
                    || reservation.get_document("reservation").is_err()
                {
                    return Err(domain(SandboxStoreError::Conflict));
                }
                hold = Some(key);
            }
        }
        let mut fields = doc! {
            "startup_command": record_bson(&command).map_err(corrupt)?,
            "startup_command_hold": record_bson(&hold).map_err(corrupt)?,
            "startup_first_input": input_evidence(admission).map_err(domain)?,
            "startup_command_origin": {"op_id": &op_id, "originating_fence": 1_i64},
        };
        if let Some(skills) = &agent.work.resolved_skills {
            fields.insert(
                "record.work.resolved_skills",
                record_bson(skills).map_err(corrupt)?,
            );
        }
        if let Some(conversation) = &agent.work.warm_conversation_id {
            fields.insert("record.work.warm_conversation_id", conversation.as_str());
        }
        let update = cma_am_mongo_primitives::guarded::transition_with_fence_where(
            &self.agents,
            session,
            agent.id.as_str(),
            1,
            "starting",
            doc! {"op_lease.op_id": &op_id, "startup_command": {"$exists": false}},
            doc! {"$set": fields},
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => AdmissionError::Driver(error),
            GuardedWriteError::Invalid(message) => corrupt(message),
        })?;
        if update != TransitionOutcome::Applied {
            return Err(domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }
}
