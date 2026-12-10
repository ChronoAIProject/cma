//! Identity checks for persisted parks superseded by retained recovery.
use super::{invalid_observation, observation_key, Document, SandboxStoreError};

pub(super) fn check_replaced(agent: &str, marker: &Document) -> Result<(), SandboxStoreError> {
    if marker.contains_key("connection") {
        return Err(invalid_observation());
    }
    let id = marker.get_str("id").map_err(|_| invalid_observation())?;
    let fence = marker.get_i64("fence").map_err(|_| invalid_observation())?;
    if marker.contains_key("operation") {
        if marker.contains_key("step") {
            return Err(invalid_observation());
        }
        let operation = marker
            .get_str("operation")
            .map_err(|_| invalid_observation())?;
        let origin = marker
            .get_i64("originating_fence")
            .map_err(|_| invalid_observation())?;
        let generation = marker
            .get_i64("generation")
            .map_err(|_| invalid_observation())?;
        if !(1..=fence).contains(&origin)
            || id != observation_key(agent, operation, origin as u64, generation)?
        {
            return Err(invalid_observation());
        }
        return Ok(());
    }

    // The pre-numbered v1 writer used a random UUID and a background work-step fence.
    let step = marker.get_str("step").map_err(|_| invalid_observation())?;
    let attempts = marker
        .get_i64("attempts")
        .map_err(|_| invalid_observation())?;
    if marker.get_str("ready_at").is_err() || u32::try_from(attempts).is_err() {
        return Err(invalid_observation());
    }
    if matches!(
        step,
        "install_skill"
            | "wait_for_workspace"
            | "add_worktree"
            | "materialize_home"
            | "open_conversation"
            | "publish_ready"
            | "publish_connection"
            | "dispatch_first_message"
            | "fence_interaction"
            | "close_process"
            | "publish_stopped"
            | "ensure_process_closed"
            | "remove_home"
            | "remove_worktree"
            | "publish_deleted"
            | "restart_conversation"
            | "restart_teardown"
            | "none"
    ) && fence > 0
        && uuid::Uuid::parse_str(id).is_ok()
        && !marker.contains_key("originating_fence")
        && !marker.contains_key("generation")
    {
        return Ok(());
    }
    Err(invalid_observation())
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
