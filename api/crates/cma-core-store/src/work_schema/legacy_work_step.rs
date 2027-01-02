//! Strip validated historical `record.work.step` discriminators at the Sandbox
//! read boundary so pre-numbered records remain readable before promotion while
//! keeping persisted MongoDB BSON intact for legacy mint preservation.

use crate::stored_value::{document, readable, StoredNull};
use mongodb::bson::{Bson, Document};

pub mod rules;

// formal: core — Apply the Sandbox record gate before borrowing work, and remove the temporary field before decoding it. | BSON Document | Reject malformed lifecycle or work before removing a step. Also decided by stored_value::rules::readable, work_schema::legacy_work_step::rules::has_historical_sandbox_lifecycle and work_schema::legacy_work_step::rules::historical_step_is_valid. | work_schema::legacy_work_step::rules::historical_work_document
pub fn strip_historical_sandbox_work_step(record: &mut Document) -> Result<(), String> {
    let lifecycle = readable(
        document(record.get("lifecycle"), StoredNull::IsMalformed),
        "invalid historical sandbox work step",
    )?;
    let work = if rules::has_historical_sandbox_lifecycle(lifecycle) {
        Some(document(record.get("work"), StoredNull::IsMalformed))
    } else {
        None
    };
    let Some(_) = rules::historical_work_document(work)? else {
        return Ok(());
    };
    let work = record
        .get_document_mut("work")
        .map_err(|_| "invalid historical sandbox work step")?;
    let Some(step) = work.remove("step") else {
        return Ok(());
    };
    validate_historical_step(&step)
}

// formal: core — Pass the exact BSON tag, field count, and both signed index widths to the historical shape rule. | work_schema::legacy_work_step::rules::historical_step_is_valid
fn validate_historical_step(step: &Bson) -> Result<(), String> {
    let invalid = || "invalid historical sandbox work step".to_owned();
    let doc = step.as_document().ok_or_else(invalid)?;
    let kind = doc.get_str("kind").map_err(|_| invalid())?;
    if rules::historical_step_is_valid(
        kind,
        doc.len(),
        super::settled_rollback::bson_i64(doc, "index"),
    ) {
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
