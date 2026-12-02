use super::*;
use crate::store::startup_open::{
    record_skills, resolved_skills, RECORD_SKILLS, RESOLVED_SKILLS, SKILL_FAILURE,
};
use mongodb::bson::serialize_to_bson;

pub(super) fn fields() -> Document {
    doc! {"startup_open_payload": 1, "startup_open_provenance": 1, (RESOLVED_SKILLS): 1,
    (RECORD_SKILLS): 1, (SKILL_FAILURE): 1}
}

impl ScopedTimeout<'_> {
    pub(super) async fn pin_open(
        &self,
        context: &OperationContext,
        payload: &OpenAgentCompletePayload,
        provenance: &MutationProvenance,
        supplied: Option<&[ResolvedAgentSkill]>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut session = self.writes.begin().await?;
        let checked = self.check(context, &mut session).await?;
        if checked != Confirmed::Applied(()) {
            session.abort_guarded().await.map_err(write_unavailable)?;
            return Ok(checked);
        }
        let encode_error =
            |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
        let encoded_payload = serialize_to_bson(payload).map_err(encode_error)?;
        let provenance = serialize_to_bson(provenance).map_err(encode_error)?;
        let mut predicate = self.filter(StartupTiming::Executing)?;
        let Some(row) = self
            .writes
            .agents
            .find_one(predicate.clone())
            .projection(fields())
            .session(&mut session)
            .await
            .map_err(write_unavailable)?
        else {
            session.abort_guarded().await.map_err(write_unavailable)?;
            return Ok(Confirmed::Superseded);
        };
        match (
            row.get("startup_open_payload"),
            row.get("startup_open_provenance"),
        ) {
            (None, None) if !row.contains_key(RESOLVED_SKILLS) => {
                predicate.insert("startup_open_payload", doc! {"$exists": false});
                predicate.insert("startup_open_provenance", doc! {"$exists": false});
            }
            (Some(existing_payload), Some(existing_provenance))
                if existing_payload == &encoded_payload && existing_provenance == &provenance =>
            {
                predicate.insert("startup_open_payload", existing_payload);
                predicate.insert("startup_open_provenance", existing_provenance);
            }
            (Some(_), Some(existing_provenance)) if existing_provenance == &provenance => {
                session.abort_guarded().await.map_err(write_unavailable)?;
                return Err(SandboxStoreError::Conflict);
            }
            _ => {
                session.abort_guarded().await.map_err(write_unavailable)?;
                return Err(SandboxStoreError::Corrupt(
                    "Agent startup Open pin has missing or conflicting provenance".into(),
                ));
            }
        }
        let skills = match resolved_skills(&row, &self.claim.agent, payload, supplied) {
            Ok(skills) => serialize_to_bson(&skills).map_err(encode_error)?,
            Err(error) => {
                session.abort_guarded().await.map_err(write_unavailable)?;
                return Err(error);
            }
        };
        let current = record_skills(&row).filter(|value| !matches!(value, Bson::Null));
        if current.is_some_and(|current| current != &skills) {
            session.abort_guarded().await.map_err(write_unavailable)?;
            return Err(SandboxStoreError::Conflict);
        }
        if current == Some(&skills) && row.get(RESOLVED_SKILLS) == Some(&skills) {
            return self.confirm_observation(&mut session, ()).await;
        }
        predicate.insert(RECORD_SKILLS, current.cloned().unwrap_or(Bson::Null));
        let pin = doc! {"startup_open_payload": encoded_payload,
        "startup_open_provenance": provenance, (RESOLVED_SKILLS): &skills, (RECORD_SKILLS): skills};
        let mut witness = pin.clone();
        witness.insert("op_lease.phase", "executing");
        self.update(
            context,
            &mut session,
            predicate,
            doc! {"$set": pin},
            witness,
        )
        .await
    }
}
