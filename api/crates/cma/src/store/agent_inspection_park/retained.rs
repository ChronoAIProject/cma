//! Park a retained connection: an attached Agent recovered without an admitted operation.
//!
//! The marker names the exact retained conversation and parent binding instead of a numbered
//! operation. Only the owner epoch that admitted the retained recovery writes it, under the same
//! observation fence as the recovery's own retry evidence. A numbered operation supersedes it.
use super::*;
use layer3_adapter::owner_protocol::OwnershipFailureReason;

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
    prior: Option<&'a Bson>,
    connection: &Document,
    binding: &Document,
) -> Option<&'a Document> {
    prior
        .and_then(Bson::as_document)
        .filter(|prior| prior.get_i64("version").ok() == Some(1))
        .filter(|prior| !prior.contains_key("operation"))
        .filter(|prior| prior.get_document("connection").ok() == Some(connection))
        .filter(|prior| prior.get_document("binding").ok() == Some(binding))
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
    prior: Option<&Bson>,
    connection: &Document,
    binding: &Document,
    epoch: i64,
) -> Result<RetainedClaim, SandboxStoreError> {
    let Some(prior) = same_custody(prior, connection, binding) else {
        return Ok(RetainedClaim::Proceed);
    };
    if prior.get_bool("inspection_confirmed").unwrap_or(false) {
        return Ok(RetainedClaim::Retire(prior.clone()));
    }
    let marker = format!("${FIELD}");
    let due = if prior.get_bool("retry").unwrap_or(false) {
        doc! {"$eq": [format!("{marker}.retry"), true]}
    } else if prior.get_datetime("probe_at").is_ok() {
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
        let custody = same_custody(prior, self.connection, self.binding)
            .filter(|prior| !prior.get_bool("inspection_confirmed").unwrap_or(false));
        if let Some(previous) = custody.filter(|previous| {
            !previous.get_bool("retry_claimed").unwrap_or(false)
                && !previous.get_bool("retry").unwrap_or(false)
                && ["revision", "epoch", "phase", "reason", "http_status"]
                    .iter()
                    .all(|field| previous.get(field) == marker.get(field))
        }) {
            let id = previous.get_str("id").map_err(|_| invalid_observation())?;
            return Ok((id.to_owned(), previous.clone(), false));
        }
        let previous = prior.and_then(Bson::as_document);
        let generation = next_observation_generation(previous)?;
        let id = new_retained_id(self.connection, generation)?;
        marker.insert("generation", generation);
        marker.insert("id", &id);
        let had_probe = custody.is_some_and(|prior| {
            prior.contains_key("probe_at") || prior.get_bool("probe_spent").unwrap_or(false)
        });
        if had_probe {
            marker.insert("probe_spent", true);
        }
        let probe = !had_probe
            && matches!(
                self.failure.reason,
                OwnershipFailureReason::Deadline | OwnershipFailureReason::TransportUnavailable
            );
        Ok((id, marker, probe))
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
mod tests {
    use super::*;
    use layer3_adapter::owner_protocol::OwnershipPhase;

    fn refusal<'a>(
        connection: &'a Document,
        binding: &'a Document,
        epoch: i64,
    ) -> RetainedRefusal<'a> {
        RetainedRefusal {
            revision: 4,
            epoch,
            connection,
            binding,
            failure: OwnershipFailure::new(
                OwnershipPhase::Challenge,
                OwnershipFailureReason::HttpAuthRefused,
            ),
        }
    }

    #[test]
    fn retained_park_replays_and_an_operator_retry_is_consumed_once() {
        let connection = doc! {
            "conversation_id": "conversation", "runtime_generation": 1_i64, "settled_fence": 3_i64,
        };
        let binding = doc! {"runtime_id": "runtime", "boot_id": "a"};
        let (id, first, probe) = refusal(&connection, &binding, 7).marker(None).unwrap();
        assert!(!probe && uuid::Uuid::parse_str(&id).is_ok());
        let parked = Bson::Document(first.clone());
        // A fresh park from the same inputs never reuses an earlier review identity.
        let (fresh, _, _) = refusal(&connection, &binding, 7).marker(None).unwrap();
        assert_ne!(fresh, id);
        // Custody compares the fence by value after its type check, never by conversion.
        assert!(!format!("{:?}", custody("$park")).contains("$toLong"));
        let (replayed, _, _) = refusal(&connection, &binding, 7)
            .marker(Some(&parked))
            .unwrap();
        assert_eq!(replayed, id);
        assert!(matches!(
            for_recovery(Some(&parked), &connection, &binding, 8).unwrap(),
            RetainedClaim::Hold
        ));
        let mut retry = first.clone();
        retry.insert("retry", true);
        let RetainedClaim::Consume { marker, .. } =
            for_recovery(Some(&Bson::Document(retry)), &connection, &binding, 8).unwrap()
        else {
            panic!("an operator retry must be consumed");
        };
        assert_ne!(marker.get_str("id").unwrap(), id);
        assert_eq!(marker.get_i64("epoch").unwrap(), 8);
        assert!(marker.get_bool("retry_claimed").unwrap() && !marker.contains_key("retry"));
        let claimed = Bson::Document(marker.clone());
        let (next, again, _) = refusal(&connection, &binding, 8)
            .marker(Some(&claimed))
            .unwrap();
        assert_ne!(next, marker.get_str("id").unwrap());
        assert!(again.get_bool("probe_spent").unwrap());
        // A new operation advances the fence: the old park no longer holds the conversation.
        let other = doc! {
            "conversation_id": "conversation", "runtime_generation": 1_i64, "settled_fence": 4_i64,
        };
        assert!(matches!(
            for_recovery(Some(&claimed), &other, &binding, 8).unwrap(),
            RetainedClaim::Proceed
        ));
        let mut numbered = first;
        numbered.insert("operation", "op");
        assert!(matches!(
            for_recovery(Some(&Bson::Document(numbered)), &connection, &binding, 8).unwrap(),
            RetainedClaim::Proceed
        ));
    }
}
