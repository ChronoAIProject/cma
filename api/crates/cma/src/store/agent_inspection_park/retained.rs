//! Park a retained connection: an attached Agent recovered without an admitted operation.
//!
//! The marker names the exact retained conversation and parent binding instead of a numbered
//! operation. Only the owner epoch that admitted the retained recovery writes it, under the same
//! observation fence as the recovery's own retry evidence. A numbered operation supersedes it.
use super::*;
use layer3_adapter::owner_protocol::OwnershipFailureReason;

mod identity;

/// Aggregation custody of a retained park: the same conversation under the same settled
/// operation custody. A settled envelope keeps only its last allocated fence; no envelope
/// is fence 0. Any admitted operation, including an executing Turn, supersedes the park.
pub(super) fn custody(marker: &str) -> Document {
    let connection = format!("{marker}.connection");
    let fence = format!("{connection}.settled_fence");
    doc! {"$and": [
        {"$eq": [{"$type": &connection}, "object"]},
        {"$eq": [format!("{connection}.conversation_id"), "$record.conversation.conversation_id"]},
        {"$eq": [format!("{connection}.runtime_generation"),
            "$record.conversation.runtime_generation"]},
        {"$eq": [{"$type": &fence}, "long"]},
        {"$cond": [
            {"$eq": [{"$type": "$op_lease"}, "object"]},
            {"$and": [
                {"$eq": [{"$size": {"$objectToArray": "$op_lease"}}, 1_i32]},
                {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
                {"$gt": [&fence, 0_i64]},
                {"$eq": ["$op_lease.op_fence", &fence]},
            ]},
            {"$and": [
                {"$in": [{"$type": "$op_lease"}, ["missing", "null"]]},
                {"$eq": [&fence, 0_i64]},
            ]},
        ]},
    ]}
}

/// The retained conversation and settled operation fence as the Agent row records them.
/// An admitted operation, including an executing Turn, has no retained park custody.
pub(in crate::store) fn connection(row: &Document) -> Option<Document> {
    let conversation = row
        .get_document("record")
        .and_then(|record| record.get_document("conversation"))
        .ok()?;
    let id = conversation.get_str("conversation_id").ok()?;
    let generation = conversation.get("runtime_generation")?.clone();
    let fence = match row.get("op_lease") {
        None | Some(Bson::Null) => 0,
        Some(Bson::Document(envelope)) if envelope.len() == 1 => match envelope.get("op_fence") {
            Some(Bson::Int64(fence)) if *fence > 0 => *fence,
            Some(Bson::Int32(fence)) if *fence > 0 => i64::from(*fence),
            _ => return None,
        },
        _ => return None,
    };
    (!id.is_empty()).then(|| {
        doc! {"conversation_id": id, "runtime_generation": generation, "settled_fence": fence}
    })
}

/// A prior marker for this exact retained conversation and parent binding.
fn same_custody<'a>(
    agent: &str,
    prior: Option<&'a Bson>,
    connection: &Document,
    binding: &Document,
) -> Result<Option<(&'a Document, RetainedFlags)>, SandboxStoreError> {
    let Some(prior) = prior else {
        return Ok(None);
    };
    let prior = prior.as_document().ok_or_else(invalid_observation)?;
    let custody = marker_custody(agent, prior)?;
    Ok(
        (custody.connection == Some(connection) && custody.binding == binding)
            .then_some((prior, custody.flags)),
    )
}

pub(in crate::store) struct MarkerCustody<'a> {
    pub(in crate::store) id: uuid::Uuid,
    pub(in crate::store) connection: Option<&'a Document>,
    pub(in crate::store) binding: &'a Document,
    pub(in crate::store) flags: RetainedFlags,
}

pub(in crate::store) fn marker_custody<'a>(
    agent: &str,
    prior: &'a Document,
) -> Result<MarkerCustody<'a>, SandboxStoreError> {
    if !matches!(prior.get("version"), Some(Bson::Int32(1) | Bson::Int64(1))) {
        return Err(invalid_observation());
    }
    let stored_binding = prior
        .get_document("binding")
        .map_err(|_| invalid_observation())?;
    let binding_identity: RuntimeBinding =
        mongodb::bson::deserialize_from_document(stored_binding.clone())
            .map_err(|_| invalid_observation())?;
    if binding_identity.runtime_id.is_empty() {
        return Err(invalid_observation());
    }
    let id = prior.get_str("id").map_err(|_| invalid_observation())?;
    let id = uuid::Uuid::parse_str(id).map_err(|_| invalid_observation())?;
    let flags = RetainedFlags::read(prior)?;
    if prior.contains_key("operation") || prior.contains_key("step") {
        identity::check_replaced(agent, prior)?;
        return Ok(MarkerCustody {
            id,
            connection: None,
            binding: stored_binding,
            flags,
        });
    }
    if (flags.inspection_confirmed && !(flags.retry_claimed && flags.probe_spent))
        || prior.contains_key("fence")
        || prior.contains_key("originating_fence")
        || !matches!(prior.get("generation"), Some(Bson::Int64(generation)) if *generation > 0)
        || !matches!(prior.get("revision"), Some(Bson::Int64(revision)) if *revision >= 0)
        || !matches!(prior.get("epoch"), Some(Bson::Int64(epoch)) if *epoch > 0)
    {
        return Err(invalid_observation());
    }
    let stored_connection = prior
        .get_document("connection")
        .map_err(|_| invalid_observation())?;
    let valid_generation = match stored_connection.get("runtime_generation") {
        Some(Bson::Int32(generation)) => *generation >= 0,
        Some(Bson::Int64(generation)) => *generation >= 0,
        _ => false,
    };
    if !stored_connection
        .get_str("conversation_id")
        .is_ok_and(|id| !id.is_empty())
        || !valid_generation
        || !matches!(stored_connection.get("settled_fence"), Some(Bson::Int64(fence)) if *fence >= 0)
    {
        return Err(invalid_observation());
    }
    Ok(MarkerCustody {
        id,
        connection: Some(stored_connection),
        binding: stored_binding,
        flags,
    })
}

/// What the retained recovery may do with the park it observed at admission.
pub(in crate::store) enum RetainedClaim {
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

pub(in crate::store) fn for_recovery(
    agent: &str,
    prior: Option<&Bson>,
    connection: &Document,
    binding: &Document,
    epoch: i64,
) -> Result<RetainedClaim, SandboxStoreError> {
    let Some((prior, flags)) = same_custody(agent, prior, connection, binding)? else {
        return Ok(RetainedClaim::Proceed);
    };
    if flags.inspection_confirmed {
        return Ok(RetainedClaim::Retire(prior.clone()));
    }
    let marker = format!("${FIELD}");
    let due = if flags.retry {
        doc! {"$eq": [format!("{marker}.retry"), true]}
    } else if flags.probe_at.is_some() {
        doc! {"$lte": [format!("{marker}.probe_at"), "$$NOW"]}
    } else {
        return Ok(RetainedClaim::Hold);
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
pub(in crate::store) struct RetainedRefusal<'a> {
    pub(in crate::store) agent: &'a str,
    pub(in crate::store) revision: i64,
    pub(in crate::store) epoch: i64,
    pub(in crate::store) connection: &'a Document,
    pub(in crate::store) binding: &'a Document,
    pub(in crate::store) failure: OwnershipFailure,
}

impl RetainedRefusal<'_> {
    /// Returns the park identity, the full marker, and whether one bounded probe is scheduled.
    pub(in crate::store) fn marker(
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
        let custody = same_custody(self.agent, prior, self.connection, self.binding)?;
        let mut had_probe = false;
        if let Some((previous, flags)) = custody {
            if !flags.inspection_confirmed {
                if !flags.retry_claimed
                    && !flags.retry
                    && ["revision", "epoch", "phase", "reason", "http_status"]
                        .iter()
                        .all(|field| previous.get(field) == marker.get(field))
                {
                    let id = previous.get_str("id").map_err(|_| invalid_observation())?;
                    return Ok((id.to_owned(), previous.clone(), false));
                }
                had_probe = flags.probe_at.is_some() || flags.probe_spent;
            }
        }
        let previous = prior.and_then(Bson::as_document);
        let generation = next_observation_generation(previous)?;
        let id = new_retained_id(self.connection, generation)?;
        marker.insert("generation", generation);
        marker.insert("id", &id);
        if had_probe {
            marker.insert("probe_spent", true);
        }
        let probe = !had_probe
            && matches!(
                self.failure.reason,
                OwnershipFailureReason::Deadline
                    | OwnershipFailureReason::LocalCapacityRefused
                    | OwnershipFailureReason::TransportUnavailable
            );
        Ok((id, marker, probe))
    }
}

pub(in crate::store) struct RetainedFlags {
    pub(in crate::store) inspection_confirmed: bool,
    pub(in crate::store) retry: bool,
    pub(super) retry_claimed: bool,
    pub(super) probe_spent: bool,
    pub(super) probe_at: Option<mongodb::bson::DateTime>,
}

impl RetainedFlags {
    fn read(marker: &Document) -> Result<Self, SandboxStoreError> {
        let probe_at = match marker.get("probe_at") {
            None => None,
            Some(Bson::DateTime(due)) => Some(*due),
            Some(_) => return Err(invalid_observation()),
        };
        Ok(Self {
            inspection_confirmed: retained_flag(marker, "inspection_confirmed")?,
            retry: retained_flag(marker, "retry")?,
            retry_claimed: retained_flag(marker, "retry_claimed")?,
            probe_spent: retained_flag(marker, "probe_spent")?,
            probe_at,
        })
    }
}

fn retained_flag(marker: &Document, field: &str) -> Result<bool, SandboxStoreError> {
    match marker.get(field) {
        None => Ok(false),
        Some(Bson::Boolean(value)) => Ok(*value),
        Some(_) => Err(invalid_observation()),
    }
}

pub(in crate::store) fn log_retained_park(
    agent: &AgentId,
    id: &str,
    epoch: i64,
    failure: OwnershipFailure,
) {
    tracing::warn!(
        agent_hash = %agent_hash(agent), epoch, park_id = %id, custody = "retained_connection",
        phase = failure.phase.as_str(), reason = failure.reason.as_str(),
        http_status = failure.http_status, "Agent runtime inspection parked"
    );
}

/// Each new park gets its own review identity. A removed park's generation restarts at 1,
/// so a deterministic identity could let an old operator review authorize a later park.
/// The caller mints it once per write; a transaction retry or replay reuses it.
fn new_retained_id(connection: &Document, generation: i64) -> Result<String, SandboxStoreError> {
    let conversation = connection
        .get_str("conversation_id")
        .map_err(|_| invalid_observation())?;
    let runtime = match connection.get("runtime_generation") {
        Some(Bson::Int64(value)) => u64::try_from(*value).ok(),
        Some(Bson::Int32(value)) => u64::try_from(*value).ok(),
        _ => None,
    };
    if conversation.is_empty() || runtime.is_none() || generation <= 0 {
        return Err(invalid_observation());
    }
    Ok(uuid::Uuid::new_v4().to_string())
}

#[cfg(test)]
mod tests;
