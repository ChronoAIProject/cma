use cma_core_store::sandbox_transactions::{
    pause_roster::{
        retained_page_complete, revive_agent_slot_available, roster_step, roster_workspace_matches,
        RosterStep,
    },
    pause_source::{pause_source_authority_matches, PauseReplayTarget, RetainedPauseSource},
};
use mongodb::bson::{doc, Document};

#[test]
fn retained_pause_source_preserves_every_coordinate() {
    let retained = RetainedPauseSource {
        runtime_id: "runtime",
        boot_id: Some("boot"),
        home_identity: "home",
        binding_generation: Some(7),
        generation_high_water: 7,
        runtime_image: "image",
        stored_image: Some("image"),
    };
    let target = PauseReplayTarget {
        runtime_id: "runtime",
        boot_id: "boot",
        home_identity: "home",
        generation: 7,
    };
    assert!(pause_source_authority_matches(&retained, &target));
    for changed in [
        PauseReplayTarget {
            runtime_id: "other",
            ..target
        },
        PauseReplayTarget {
            boot_id: "other",
            ..target
        },
        PauseReplayTarget {
            home_identity: "other",
            ..target
        },
        PauseReplayTarget {
            generation: 8,
            ..target
        },
    ] {
        assert!(!pause_source_authority_matches(&retained, &changed));
    }
    for changed in [
        RetainedPauseSource {
            boot_id: None,
            ..retained
        },
        RetainedPauseSource {
            binding_generation: None,
            ..retained
        },
        RetainedPauseSource {
            generation_high_water: 8,
            ..retained
        },
        RetainedPauseSource {
            stored_image: None,
            ..retained
        },
        RetainedPauseSource {
            stored_image: Some("other"),
            ..retained
        },
    ] {
        assert!(!pause_source_authority_matches(&changed, &target));
    }
}

#[test]
fn pause_page_capacity_is_exclusive() {
    assert!(revive_agent_slot_available(31, 32));
    assert!(!revive_agent_slot_available(32, 32));
    assert!(!revive_agent_slot_available(33, 32));
    assert!(!revive_agent_slot_available(0, 0));
}

#[test]
fn pause_roster_workspace_matches_both_parent_and_owner() {
    assert!(roster_workspace_matches(
        ("sandbox", "owner"),
        "sandbox",
        "owner"
    ));
    assert!(!roster_workspace_matches(
        ("other", "owner"),
        "sandbox",
        "owner"
    ));
    assert!(!roster_workspace_matches(
        ("sandbox", "other"),
        "sandbox",
        "owner"
    ));
}

#[test]
fn pause_overflow_checks_the_actual_bson_id() {
    fn complete(row: Option<&Document>) -> Result<bool, String> {
        retained_page_complete(row.map(|values| values.get_str("_id").map_err(|e| e.to_string())))
    }

    assert_eq!(complete(None), Ok(true));
    assert_eq!(complete(Some(&doc! {"_id": "extra"})), Ok(false));
    for bad in [doc! {"_id": 17}, doc! {}] {
        assert_eq!(
            complete(Some(&bad)),
            Err(bad.get_str("_id").unwrap_err().to_string())
        );
    }
}

#[test]
fn pause_roster_rejects_a_short_page_with_pending_profiles() {
    assert_eq!(roster_step(false, 0, 32), RosterStep::Complete);
    assert_eq!(roster_step(true, 31, 32), RosterStep::Conflict);
    assert_eq!(roster_step(true, 32, 32), RosterStep::ReadNext);
}
