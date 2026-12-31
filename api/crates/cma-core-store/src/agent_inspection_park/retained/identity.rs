//! Identity checks for persisted parks superseded by retained recovery.
use super::rules::{replaced_marker_valid, ReplacedMarker};
use super::{invalid_observation, number, observation_key, text, Document, ParkNumber, ParkText};
use layer2_core::sandbox::store::SandboxStoreError;

/// A numbered park derives its identity from its operation. The pre-numbered v1 writer used a
/// random UUID and a background work-step fence.
// formal: core — Accept only a complete numbered or earlier work-step park. | BSON, digest and UUID libraries | Observe each stored field and derive the numbered identity from the park's own operation. | agent_inspection_park::rules::replaced_marker_valid
pub(super) fn check_replaced(agent: &str, marker: &Document) -> Result<(), SandboxStoreError> {
    let (id, operation) = (text(marker, "id"), text(marker, "operation"));
    let origin = number(marker, "originating_fence");
    let generation = number(marker, "generation");
    let derived = match (operation, origin, generation) {
        (ParkText::Text(operation), ParkNumber::Int64(origin), ParkNumber::Int64(generation)) => {
            u64::try_from(origin)
                .ok()
                .and_then(|origin| observation_key(agent, operation, origin, generation).ok())
        }
        _ => None,
    };
    let stored = ReplacedMarker {
        connection_present: marker.contains_key("connection"),
        id,
        derived_id: derived.as_deref(),
        id_is_uuid: matches!(id, ParkText::Text(id) if uuid::Uuid::parse_str(id).is_ok()),
        fence: number(marker, "fence"),
        operation,
        originating_fence: origin,
        generation,
        step: text(marker, "step"),
        attempts: number(marker, "attempts"),
        ready_at: text(marker, "ready_at"),
    };
    if replaced_marker_valid(&stored) {
        Ok(())
    } else {
        Err(invalid_observation())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{doc, for_recovery, Bson, RetainedClaim};
    use super::SandboxStoreError;

    #[test]
    fn writer_shaped_pre_numbered_v1_marker_permits_recovery() {
        let connection = doc! {"conversation_id": "conversation", "runtime_generation": 1_i64,
        "settled_fence": 3_i64};
        let binding = doc! {"runtime_id": "runtime", "runtime_version": "fixture",
        "bound_at": "2026-01-01T00:00:00Z"};
        let legacy = doc! {
            "version": 1_i64, "id": uuid::Uuid::new_v4().to_string(),
            "step": "publish_connection", "fence": 3_i64, "epoch": 7_i64,
            "ready_at": "2026-01-01T00:00:00Z", "attempts": 1_i64,
            "phase": "challenge", "reason": "http_auth_refused", "http_status": Bson::Null,
            "binding": &binding,
        };
        assert!(matches!(
            for_recovery(
                "agt_fixture",
                Some(&Bson::Document(legacy.clone())),
                &connection,
                &binding,
                8
            )
            .unwrap(),
            RetainedClaim::Proceed
        ));
        let mut mixed = legacy.clone();
        mixed.insert("connection", &connection);
        let mut cases = vec![mixed];
        for (field, value) in [
            ("ready_at", None),
            ("ready_at", Some(Bson::Int64(1))),
            ("attempts", None),
            ("attempts", Some(Bson::Int32(1))),
            ("attempts", Some(Bson::Int64(-1))),
            ("attempts", Some(Bson::Int64(i64::from(u32::MAX) + 1))),
        ] {
            let mut malformed = legacy.clone();
            match value {
                Some(value) => {
                    malformed.insert(field, value);
                }
                None => {
                    malformed.remove(field);
                }
            }
            cases.push(malformed);
        }
        for malformed in cases {
            assert!(matches!(
                for_recovery(
                    "agt_fixture",
                    Some(&Bson::Document(malformed)),
                    &connection,
                    &binding,
                    8
                ),
                Err(SandboxStoreError::Corrupt(_))
            ));
        }
    }
}
