//! Park a retained connection: an attached Agent recovered without an admitted operation.
//!
//! The marker names the exact retained conversation and parent binding instead of a numbered
//! operation. Only the owner epoch that admitted the retained recovery writes it, under the same
//! observation fence as the recovery's own retry evidence. A numbered operation supersedes it.
use super::rules::{
    park_readable, park_replaced, read_flags, recovery_plan, retained_key_accepted,
    retained_marker_valid, retained_refusal, settled_connection_fence, CurrentRetained, ParkDate,
    ParkEnvelope, ParkFlag, PriorRetained, RecoveryPlan, RetainedMarker, StoredParkFlags,
};
use super::*;

mod identity;

// BSON declares the stored value, so the verifier cannot see it. Each conversion below names the
// type of one field and copies its payload; the rules decide what the type means.
impl From<Option<&Bson>> for ParkEnvelope {
    // formal: blocked — Name the type of the stored operation envelope, its size and its fence. | BSON value type | The verifier does not see the value; the test stores every BSON type. | agent_inspection_park::each_stored_type_is_read_by_its_field
    fn from(stored: Option<&Bson>) -> Self {
        match stored {
            None | Some(Bson::Null) => Self::Absent,
            Some(Bson::Document(envelope)) => Self::Document {
                fields: envelope.len(),
                fence: number(envelope, "op_fence"),
            },
            Some(_) => Self::Other,
        }
    }
}

impl From<Option<&Bson>> for ParkFlag {
    // formal: blocked — Name the type of a stored flag and copy the flag. | BSON value type | The verifier does not see the value; the test stores every BSON type. | agent_inspection_park::each_stored_type_is_read_by_its_field
    fn from(stored: Option<&Bson>) -> Self {
        match stored {
            None => Self::Absent,
            Some(Bson::Boolean(value)) => Self::Value(*value),
            Some(_) => Self::Other,
        }
    }
}

impl From<Option<&Bson>> for ParkDate {
    // formal: blocked — Name the type of a stored date. | BSON value type | The verifier does not see the value; the test stores every BSON type. | agent_inspection_park::each_stored_type_is_read_by_its_field
    fn from(stored: Option<&Bson>) -> Self {
        match stored {
            None => Self::Absent,
            Some(Bson::DateTime(_)) => Self::At,
            Some(_) => Self::Other,
        }
    }
}

/// Aggregation custody of a retained park: the same conversation under the same settled
/// operation custody. A settled envelope keeps only its last allocated fence; no envelope
/// is fence 0. Any admitted operation, including an executing Turn, supersedes the park.
// formal: core — Match the park's conversation and settled fence with the Agent row. | MongoDB aggregation | Encode the resolved stored types and the two envelope shapes. | agent_inspection_park::rules::hold_query
pub(super) fn custody(marker: &str) -> Document {
    let query = hold_query();
    let connection = format!("{marker}.connection");
    let fence = format!("{connection}.settled_fence");
    doc! {"$and": [
        {"$eq": [{"$type": &connection}, query.document_type]},
        {"$eq": [format!("{connection}.conversation_id"), "$record.conversation.conversation_id"]},
        {"$eq": [format!("{connection}.runtime_generation"),
            "$record.conversation.runtime_generation"]},
        {"$eq": [{"$type": &fence}, query.fence_type]},
        {"$cond": [
            {"$eq": [{"$type": "$op_lease"}, query.document_type]},
            {"$and": [
                {"$eq": [{"$size": {"$objectToArray": "$op_lease"}}, query.lease_fields]},
                {"$in": [{"$type": "$op_lease.op_fence"}, query.lease_fence_types.to_vec()]},
                {"$gt": [&fence, query.no_fence]},
                {"$eq": ["$op_lease.op_fence", &fence]},
            ]},
            {"$and": [
                {"$in": [{"$type": "$op_lease"}, query.absent_lease_types.to_vec()]},
                {"$eq": [&fence, query.no_fence]},
            ]},
        ]},
    ]}
}

/// The retained conversation and settled operation fence as the Agent row records them.
/// An admitted operation, including an executing Turn, has no retained park custody.
// formal: core — Name the retained conversation only under a settled operation envelope. | BSON | Pass the stored conversation, its generation and the envelope by their stored types. | agent_inspection_park::rules::settled_connection_fence
pub fn connection(row: &Document) -> Option<Document> {
    let conversation = row
        .get_document("record")
        .and_then(|record| record.get_document("conversation"))
        .ok()?;
    let id = conversation.get_str("conversation_id").ok();
    let fence = settled_connection_fence(
        id.map(str::as_bytes),
        number(conversation, "runtime_generation"),
        row.get("op_lease").into(),
    )?;
    let generation = conversation.get("runtime_generation")?.clone();
    Some(doc! {"conversation_id": id?, "runtime_generation": generation, "settled_fence": fence})
}

/// The earlier marker with the retained conversation and parent binding that it names.
// formal: core — Decode the earlier park and borrow its two stored documents. | BSON | A missing value is no park; any other value must pass the marker check. | agent_inspection_park::rules::retained_marker_valid
fn prior_retained<'a>(
    agent: &str,
    prior: Option<&'a Bson>,
) -> Result<Option<PriorRetained<'a, Document>>, SandboxStoreError> {
    let Some(prior) = prior else {
        return Ok(None);
    };
    let prior = prior.as_document().ok_or_else(invalid_observation)?;
    let custody = marker_custody(agent, prior)?;
    Ok(Some(PriorRetained {
        marker: prior,
        connection: custody.connection,
        binding: custody.binding,
        flags: custody.flags,
    }))
}

// formal: blocked — Compare two stored documents exactly, including the order of their fields. | BSON equality | The library compares the two complete documents. | agent_inspection_park::a_repeated_refusal_keeps_its_retained_park
pub(crate) fn same_document(stored: &Document, current: &Document) -> bool {
    stored == current
}

// formal: blocked — Compare one stored field exactly; a missing field equals only a missing field. | BSON equality | The library compares the two optional values. | agent_inspection_park::a_repeated_refusal_keeps_its_retained_park
pub(super) fn same_field(stored: &Document, current: &Document, field: &str) -> bool {
    stored.get(field) == current.get(field)
}

pub struct MarkerCustody<'a> {
    pub id: uuid::Uuid,
    pub connection: Option<&'a Document>,
    pub binding: &'a Document,
    pub flags: ParkFlags,
}

/// Decode a stored park, or refuse it as corrupt when any part is not a readable park.
// formal: core — Accept only a complete retained park. | BSON, UUID and runtime binding types | Observe the exact stored types, then check the identity, flags and coordinates; one replaced park goes to its own check. | agent_inspection_park::rules::retained_marker_valid
pub fn marker_custody<'a>(
    agent: &str,
    prior: &'a Document,
) -> Result<MarkerCustody<'a>, SandboxStoreError> {
    let binding = prior
        .get_document("binding")
        .map_err(|_| invalid_observation())?;
    let runtime: RuntimeBinding = mongodb::bson::deserialize_from_document(binding.clone())
        .map_err(|_| invalid_observation())?;
    let id = prior
        .get_str("id")
        .ok()
        .and_then(|id| uuid::Uuid::parse_str(id).ok());
    let readable = park_readable(
        number(prior, "version"),
        id.is_some(),
        runtime.runtime_id.as_bytes(),
    );
    let (true, Some(id)) = (readable, id) else {
        return Err(invalid_observation());
    };
    let flags = stored_flags(prior)?;
    if park_replaced(text(prior, "operation"), text(prior, "step")) {
        identity::check_replaced(agent, prior)?;
        return Ok(MarkerCustody {
            id,
            connection: None,
            binding,
            flags,
        });
    }
    let connection = prior
        .get_document("connection")
        .map_err(|_| invalid_observation())?;
    let stored = RetainedMarker {
        fence: number(prior, "fence"),
        originating_fence: number(prior, "originating_fence"),
        generation: number(prior, "generation"),
        revision: number(prior, "revision"),
        epoch: number(prior, "epoch"),
        conversation: connection
            .get_str("conversation_id")
            .ok()
            .map(str::as_bytes),
        conversation_generation: number(connection, "runtime_generation"),
        settled_fence: number(connection, "settled_fence"),
    };
    if !retained_marker_valid(&stored, &flags) {
        return Err(invalid_observation());
    }
    Ok(MarkerCustody {
        id,
        connection: Some(connection),
        binding,
        flags,
    })
}

/// What the retained recovery may do with the park it observed at admission.
pub enum RetainedClaim {
    /// No park holds this retained conversation.
    Proceed,
    /// An operator retry or a due probe: consume it under this owner before receiver I/O.
    Consume { marker: Document, due: Document },
    /// The park still holds the conversation.
    Hold,
    /// A receiver accepted this custody after a consumed retry. Only its removal remains,
    /// which needs no receiver exchange.
    Retire(Document),
}

// formal: core — Retire, consume, hold or pass the park of this retained conversation. | BSON | Compare the stored documents, then encode the consumed retry and its due condition. | agent_inspection_park::rules::recovery_plan
pub fn for_recovery(
    agent: &str,
    prior: Option<&Bson>,
    connection: &Document,
    binding: &Document,
    epoch: i64,
) -> Result<RetainedClaim, SandboxStoreError> {
    let observed = prior_retained(agent, prior)?;
    let plan = recovery_plan(observed.as_ref(), connection, binding, same_document);
    let Some(PriorRetained { marker: prior, .. }) = observed else {
        return Ok(RetainedClaim::Proceed);
    };
    let marker = format!("${FIELD}");
    let due = match plan {
        RecoveryPlan::Proceed => return Ok(RetainedClaim::Proceed),
        RecoveryPlan::Retire => return Ok(RetainedClaim::Retire(prior.clone())),
        RecoveryPlan::Hold => return Ok(RetainedClaim::Hold),
        RecoveryPlan::ConsumeRetry => doc! {"$eq": [format!("{marker}.retry"), true]},
        RecoveryPlan::ConsumeProbe => {
            doc! {"$lte": [format!("{marker}.probe_at"), hold_query().server_time]}
        }
    };
    let mut consumed = prior.clone();
    consumed.remove("probe_at");
    consumed.remove("retry");
    consumed.insert("probe_spent", true);
    consumed.insert("retry_claimed", true);
    consumed.insert("epoch", epoch);
    let generation = next_observation_generation(Some(prior))?;
    consumed.insert("id", new_retained_id(connection, generation)?);
    consumed.insert("generation", generation);
    Ok(RetainedClaim::Consume {
        marker: consumed,
        due,
    })
}

/// The marker recorded after a receiver refused this retained recovery.
pub struct RetainedRefusal<'a> {
    pub agent: &'a str,
    pub revision: i64,
    pub epoch: i64,
    pub connection: &'a Document,
    pub binding: &'a Document,
    pub failure: OwnershipFailure,
}

impl RetainedRefusal<'_> {
    /// Returns the park identity, the full marker, and whether one bounded probe is scheduled.
    // formal: core — Keep a repeated park, or replace it with one bounded probe. | BSON and UUID | Compare the stored report fields and encode the new marker with its next observation. | agent_inspection_park::rules::retained_refusal
    pub fn marker(
        &self,
        prior: Option<&Bson>,
    ) -> Result<(String, Document, bool), SandboxStoreError> {
        let mut marker = doc! {
            "version": 1_i64, "revision": self.revision, "epoch": self.epoch,
            "connection": self.connection.clone(), "binding": self.binding.clone(),
            "phase": self.failure.phase.as_str(), "reason": self.failure.reason.as_str(),
            "http_status": self.failure.http_status.map(i32::from),
        };
        // A confirmed marker records a completed retry; a new refusal starts afresh.
        let observed = prior_retained(self.agent, prior)?;
        let current = CurrentRetained {
            marker: &marker,
            connection: self.connection,
            binding: self.binding,
        };
        let plan = retained_refusal(
            observed.as_ref(),
            &current,
            same_document,
            same_field,
            self.failure.reason.as_str(),
        );
        let previous = observed.map(|previous| previous.marker);
        let (probe_spent, probe) = match plan {
            RefusalPlan::Replay => {
                let previous = previous.ok_or_else(invalid_observation)?;
                let id = previous.get_str("id").map_err(|_| invalid_observation())?;
                return Ok((id.to_owned(), previous.clone(), false));
            }
            RefusalPlan::Park { probe_spent, probe } => (probe_spent, probe),
        };
        let generation = next_observation_generation(previous)?;
        let id = new_retained_id(self.connection, generation)?;
        marker.insert("generation", generation);
        marker.insert("id", &id);
        if probe_spent {
            marker.insert("probe_spent", true);
        }
        Ok((id, marker, probe))
    }
}

// formal: core — Read the park's progress, or refuse it as corrupt. | BSON | Pass each optional flag and the optional date by its stored type. | agent_inspection_park::rules::read_flags
fn stored_flags(marker: &Document) -> Result<ParkFlags, SandboxStoreError> {
    read_flags(&StoredParkFlags {
        inspection_confirmed: marker.get("inspection_confirmed").into(),
        retry: marker.get("retry").into(),
        retry_claimed: marker.get("retry_claimed").into(),
        probe_spent: marker.get("probe_spent").into(),
        probe_at: marker.get("probe_at").into(),
    })
    .ok_or_else(invalid_observation)
}

// formal: blocked — Log the recorded park for operators. | tracing subscriber | The line carries the digest, epoch, identity and reported failure. | agent_inspection_park::a_repeated_refusal_keeps_its_retained_park
pub fn log_retained_park(agent: &AgentId, id: &str, epoch: i64, failure: OwnershipFailure) {
    tracing::warn!(
        agent_hash = %agent_hash(agent), epoch, park_id = %id, custody = "retained_connection",
        phase = failure.phase.as_str(), reason = failure.reason.as_str(),
        http_status = failure.http_status, "Agent runtime inspection parked"
    );
}

/// Each new park gets its own review identity. A removed park's generation restarts at 1,
/// so a deterministic identity could let an old operator review authorize a later park.
/// The caller mints it once per write; a transaction retry or replay reuses it.
// formal: core — Mint an identity only for a named conversation generation and a positive observation. | BSON and UUID | Observe the exact stored generation, then draw a random UUID. | agent_inspection_park::rules::retained_key_accepted
fn new_retained_id(connection: &Document, generation: i64) -> Result<String, SandboxStoreError> {
    let conversation = connection.get_str("conversation_id").ok();
    let runtime = number(connection, "runtime_generation");
    if !retained_key_accepted(conversation.map(str::as_bytes), runtime, generation) {
        return Err(invalid_observation());
    }
    Ok(uuid::Uuid::new_v4().to_string())
}

#[cfg(test)]
mod tests;
