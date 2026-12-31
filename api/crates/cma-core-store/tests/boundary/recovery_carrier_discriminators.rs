use cma_core_store::agent_capacity_recovery::carrier_discriminators::*;
use mongodb::bson::{doc, spec::BinarySubtype, Binary};

#[test]
fn work_version_requires_the_original_bson_integer() {
    let row = doc! {"version": 1_i32, "wrong_width": 1_i64, "unknown": 2_i32};
    assert!(recovery_work_version_matches(row.get_i32("version").ok()));
    for key in ["wrong_width", "unknown", "missing"] {
        assert!(!recovery_work_version_matches(row.get_i32(key).ok()));
    }
}

#[test]
fn work_phases_keep_all_and_only_the_original_tags() {
    for phase in ["admitted", "attaching", "completed", "superseded"] {
        assert!(recovery_work_phase_matches(phase));
    }
    for phase in ["", "Completed", "waiting", "superseded "] {
        assert!(!recovery_work_phase_matches(phase));
    }
}

#[test]
fn result_digest_requires_generic_binary_at_exact_length() {
    for (subtype, count, expected) in [
        (BinarySubtype::Generic, 32, true),
        (BinarySubtype::Generic, 31, false),
        (BinarySubtype::Generic, 33, false),
        (BinarySubtype::UserDefined(0x80), 32, false),
    ] {
        let row = doc! {"digest": Binary { subtype, bytes: vec![0; count] }};
        let size = row
            .get_binary_generic("digest")
            .ok()
            .map(|bytes| bytes.len());
        assert_eq!(recovery_result_digest_size_matches(size), expected);
    }
    assert!(!recovery_result_digest_size_matches(None));
}

#[test]
fn open_step_keeps_its_exact_stored_tag() {
    assert!(recovery_open_step_matches("open_conversation"));
    assert!(!recovery_open_step_matches("open"));
    assert!(!recovery_open_step_matches("OpenConversation"));
}
