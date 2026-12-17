//! Strip validated historical `record.work.step` discriminators at the Sandbox
//! read boundary so pre-numbered records remain readable before promotion while
//! keeping persisted MongoDB BSON intact for legacy mint preservation.

use mongodb::bson::{Bson, Document};

const HISTORICAL_UNIT_STEPS: &[&str] = &[
    "provision_runtime",
    "run_install",
    "mint_initial_credential",
    "deliver_initial_credential",
    "activate",
    "wait_for_credential_rotation",
    "mint_rotated_credential",
    "deliver_rotated_credential",
    "revoke_rotated_credential",
    "finish_credential_rotation",
    "run_lifecycle_operation",
    "stop_agents",
    "revoke_retirement_credentials",
    "teardown_runtime",
    "mark_retired",
    "retry_retired_revocations",
    "wait_for_purge",
    "purge",
    "none",
];

pub(super) fn strip_historical_sandbox_work_step(record: &mut Document) -> Result<(), String> {
    if record.get_document("lifecycle").is_err() {
        return Ok(());
    }
    let Ok(work) = record.get_document_mut("work") else {
        return Ok(());
    };
    let Some(step) = work.remove("step") else {
        return Ok(());
    };
    validate_historical_step(&step)
}

fn validate_historical_step(step: &Bson) -> Result<(), String> {
    let invalid = || "invalid historical sandbox work step".to_owned();
    let doc = step.as_document().ok_or_else(invalid)?;
    let kind = doc.get_str("kind").map_err(|_| invalid())?;
    if kind == "create_profile_workspace" {
        if doc.len() != 2 {
            return Err(invalid());
        }
        let valid_index = match doc.get("index") {
            Some(Bson::Int32(value)) => u16::try_from(*value).is_ok(),
            Some(Bson::Int64(value)) => u16::try_from(*value).is_ok(),
            _ => false,
        };
        return if valid_index { Ok(()) } else { Err(invalid()) };
    }
    if doc.len() == 1 && HISTORICAL_UNIT_STEPS.contains(&kind) {
        Ok(())
    } else {
        Err(invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn strips_valid_historical_sandbox_work_steps_only() {
        let mut mint = doc! {
            "lifecycle": {},
            "work": {"step": {"kind": "mint_initial_credential"}, "attempts": 0_i64},
        };
        strip_historical_sandbox_work_step(&mut mint).unwrap();
        assert!(!mint.get_document("work").unwrap().contains_key("step"));

        let mut workspace_step = doc! {
            "lifecycle": {},
            "work": {"step": {"kind": "create_profile_workspace", "index": 3_i32}},
        };
        strip_historical_sandbox_work_step(&mut workspace_step).unwrap();
        assert!(!workspace_step
            .get_document("work")
            .unwrap()
            .contains_key("step"));

        let mut non_sandbox = doc! {
            "work": {"step": {"kind": "mint_initial_credential"}},
        };
        strip_historical_sandbox_work_step(&mut non_sandbox).unwrap();
        assert!(non_sandbox
            .get_document("work")
            .unwrap()
            .contains_key("step"));
    }

    #[test]
    fn rejects_malformed_or_unknown_historical_sandbox_work_steps() {
        for bad in [
            Bson::String("mint_initial_credential".into()),
            Bson::Document(doc! {"kind": "invented_step"}),
            Bson::Document(doc! {"kind": "mint_initial_credential", "extra": 1_i32}),
            Bson::Document(doc! {"kind": "create_profile_workspace"}),
            Bson::Document(doc! {"kind": "create_profile_workspace", "index": -1_i32}),
            Bson::Document(doc! {"kind": "create_profile_workspace", "index": 70_000_i64}),
            Bson::Document(
                doc! {"kind": "create_profile_workspace", "index": 1_i32, "extra": true},
            ),
        ] {
            let mut record = doc! {"lifecycle": {}, "work": {"step": bad}};
            assert!(strip_historical_sandbox_work_step(&mut record).is_err());
        }
    }
}
