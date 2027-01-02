//! Preserve rollout and lease authority while removing personal cohort references.
use super::super::reference_hold_rules::{
    gate_rollout_enabled, gate_slots, slot_matches, GateSlot, GateSlots,
};
use super::super::residue_rules::observed_any;
use super::{array_mentions, outcome, Error, Redaction};
use crate::store::{
    agent_log_segments::writer_gate::{GateName, GateRecord},
    durability::majority_collection,
};
use mongodb::{
    bson::{self, doc, Bson, DateTime, Document},
    Database,
};
use std::collections::BTreeSet;

const COLLECTION: &str = "agent_log_gates";
// formal: no decision — Render the leading Agent field of the stored publication identity.
fn slot_prefixes(agents: &BTreeSet<String>) -> Vec<Vec<u8>> {
    agents
        .iter()
        .map(|agent| format!("{}:{agent}:", agent.len()).into_bytes())
        .collect()
}

// formal: core — Wait for every scoped live slot and preserve all outside-cohort rollout authority. | MongoDB writer gate | Use the complete selected expiry list, retaining the existing server-clock and full slot CAS. | store::account_erasure::reference_hold_rules::gate_slots
pub(super) async fn redact(
    db: &Database,
    row: &Document,
    subjects: &BTreeSet<String>,
    agents: &BTreeSet<String>,
    now: &str,
) -> Result<Redaction, Error> {
    let policy = row.get_document("policy").ok();
    let prefixes = slot_prefixes(agents);
    let matches = observed_any(&[
        array_mentions(policy.and_then(|p| p.get_array("owners").ok()), subjects),
        array_mentions(policy.and_then(|p| p.get_array("agents").ok()), agents),
        row.get_array("slots").ok().is_some_and(|slots| {
            slots.iter().any(|value| {
                value
                    .as_document()
                    .and_then(|s| s.get_str("holder").ok())
                    .is_some_and(|holder| slot_matches(holder.as_bytes(), &prefixes))
            })
        }),
    ]);
    if !matches {
        return Ok(Redaction::Unchanged);
    }
    let invalid = || Error::InvalidRecord(COLLECTION);
    let name = match row.get_str("_id").map_err(|_| invalid())? {
        "agent_log_segments_v1" => GateName::Segments,
        "agent_log_capacity_recovery_v1" => GateName::CapacityRecovery,
        _ => return Err(invalid()),
    };
    let gate = GateRecord::read(name, row.clone()).map_err(|_| invalid())?;
    let now = DateTime::parse_rfc3339_str(now).map_err(|_| invalid())?;
    let observations: Vec<_> = gate
        .slots
        .iter()
        .map(|slot| GateSlot {
            scoped: slot_matches(slot.holder.as_bytes(), &prefixes),
            expires_at: slot.expires_at.timestamp_millis(),
        })
        .collect();
    // A fast caller clock is checked again by the existing server-time CAS.
    let GateSlots::Remove(expired) = gate_slots(&observations, now.timestamp_millis()) else {
        return Ok(Redaction::Waiting);
    };
    let mut next = gate.clone();
    next.policy.owners.retain(|owner| !subjects.contains(owner));
    next.policy.agents.retain(|agent| !agents.contains(agent));
    next.policy.enabled = gate_rollout_enabled(
        next.policy.enabled,
        next.policy.owners.len(),
        next.policy.agents.len(),
        next.policy.basis_points == 0,
    );
    next.slots
        .retain(|slot| !slot_matches(slot.holder.as_bytes(), &prefixes));
    next.revision = gate.revision.checked_add(1).ok_or_else(invalid)?;
    let replacement = bson::serialize_to_document(&next).map_err(|_| invalid())?;
    GateRecord::read(name, replacement.clone()).map_err(|_| invalid())?;
    // Claim changes the admission fence; renew and consume change only slots.
    // Comparing both avoids overwriting a live permit at the same revision.
    let mut filter = doc! {"_id":name.as_str(),"format_version":1_i64,"revision":gate.revision,
    "admission_fence":gate.admission_fence,"slots":{"$eq":row.get("slots").cloned().ok_or_else(invalid)?}};
    if !expired.is_empty() {
        let conditions: Vec<Bson> = expired
            .into_iter()
            .map(|expires_at| doc! {"$lte":[DateTime::from_millis(expires_at),"$$NOW"]}.into())
            .collect();
        filter.insert("$expr", doc! {"$and":conditions});
    }
    let result = majority_collection::<Document>(db, COLLECTION)
        .replace_one(filter, replacement)
        .await?;
    Ok(outcome(result.matched_count == 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scoped_slot_must_expire_before_the_gate_can_change() {
        let first = GateSlot {
            scoped: true,
            expires_at: 5,
        };
        let foreign = GateSlot {
            scoped: false,
            expires_at: 30,
        };
        let last = GateSlot {
            scoped: true,
            expires_at: 9,
        };
        assert_eq!(gate_slots(&[first, foreign, last], 8), GateSlots::Wait);
        assert_eq!(
            gate_slots(&[first, foreign, last], 9),
            GateSlots::Remove(vec![5, 9])
        );
        assert_eq!(gate_slots(&[foreign], 9), GateSlots::Remove(vec![]));
        assert!(!gate_rollout_enabled(true, 0, 0, true));
        assert!(gate_rollout_enabled(true, 0, 1, true));
        assert!(gate_rollout_enabled(true, 1, 0, true));
        assert!(gate_rollout_enabled(true, 0, 0, false));
        assert!(!gate_rollout_enabled(false, 0, 0, false));
    }

    #[test]
    fn the_slot_holder_starts_with_an_entire_cohort_agent() {
        let prefixes = slot_prefixes(&BTreeSet::from(["foreign".into(), "é".into()]));
        assert!(slot_matches("2:é:incarnation:3:key".as_bytes(), &prefixes));
        assert!(!slot_matches("1:é:incarnation:3:key".as_bytes(), &prefixes));
        assert!(!slot_matches("2:éXincarnation:3:key".as_bytes(), &prefixes));
        assert!(!slot_matches("2:é".as_bytes(), &prefixes));
    }
}
