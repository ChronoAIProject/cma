//! Boundary tests for the inputs of automatic maintenance.
use cma_sandbox_domain::inactivity::inactivity_pause_notice;
use cma_sandbox_domain::inventory::{
    inventory_error, inventory_refusal, runtime_entry_valid, InventoryRefusal, ProviderInventory,
    RuntimeEntry, RuntimeStatus,
};
use cma_sandbox_domain::pause::{idle_minutes, unrefused_pause, QuietRefusal};
use cma_types::CoreError;
use serde_json::json;

const NOW: &str = "2026-01-02T03:04:05Z";

fn runtime(id: &str, generation: u64) -> RuntimeEntry {
    RuntimeEntry {
        runtime_id: id.into(),
        generation,
        owner_reference: None,
        status: RuntimeStatus::Ready,
    }
}

#[test]
fn a_pause_needs_a_known_time_and_no_refusal() {
    assert!(unrefused_pause::<QuietRefusal>(Some(None)));
    assert!(!unrefused_pause(Some(Some(QuietRefusal::OpenSession))));
    assert!(!unrefused_pause::<QuietRefusal>(None));
}

#[test]
fn the_notice_names_whole_minutes() {
    for (seconds, minutes) in [(0, 0), (59, 0), (60, 1), (119, 1), (3_600, 60)] {
        assert_eq!(idle_minutes(seconds), minutes);
        assert_eq!(
            inactivity_pause_notice(seconds),
            format!("Your sandbox has been idle for {minutes} minutes and was paused. Send a message to continue.")
        );
    }
    assert_eq!(idle_minutes(u64::MAX), u64::MAX / 60);
}

#[test]
fn a_runtime_entry_needs_a_name_and_a_generation() {
    for id in ["", " ", "\t\n", "\u{3000}", "\u{a0}"] {
        assert!(id.trim().is_empty() && !runtime_entry_valid(&runtime(id, 1)));
        assert!(matches!(
            runtime(id, 1).validate(),
            Err(CoreError::InvalidRequest(_))
        ));
    }
    for id in ["a", " a ", "\u{200b}"] {
        assert!(!id.trim().is_empty() && runtime_entry_valid(&runtime(id, 1)));
        assert!(runtime(id, u64::MAX).validate().is_ok());
        assert!(runtime(id, 0).validate().is_err());
    }
}

#[test]
fn each_inventory_refusal_keeps_its_error() {
    let time = CoreError::InvalidRequest("runtime inventory requires an observation time".into());
    let entry = CoreError::InvalidRequest(
        "runtime inventory entries require an id and positive generation".into(),
    );
    let repeated =
        CoreError::InvalidState("runtime inventory repeated an identity and generation".into());
    for (refusal, error) in [
        (InventoryRefusal::Time, &time),
        (InventoryRefusal::Entry, &entry),
        (InventoryRefusal::Repeated, &repeated),
    ] {
        assert_eq!(&inventory_error(refusal), error);
        assert_eq!(&CoreError::from(refusal), error);
    }
    let checked = |observed_at: &str, runtimes: Vec<RuntimeEntry>| {
        ProviderInventory {
            observed_at: observed_at.into(),
            runtimes,
        }
        .validate()
    };
    assert_eq!(checked("", vec![]), Err(time));
    assert_eq!(checked(NOW, vec![runtime("a", 0)]), Err(entry.clone()));
    assert_eq!(runtime("a", 0).validate(), Err(entry));
    assert_eq!(
        checked(NOW, vec![runtime("a", 1), runtime("a", 1)]),
        Err(repeated)
    );
}

#[test]
fn an_inventory_is_refused_in_a_fixed_order() {
    let (a, b, bad) = (runtime("a", 1), runtime("b", 1), runtime("", 1));
    let twice = [a.clone(), b.clone(), a.clone()];
    assert_eq!(
        inventory_refusal(" ", &[bad.clone()]),
        Some(InventoryRefusal::Time)
    );
    assert_eq!(
        inventory_refusal(NOW, &[a.clone(), a.clone(), bad]),
        Some(InventoryRefusal::Entry)
    );
    assert_eq!(
        inventory_refusal(NOW, &twice),
        Some(InventoryRefusal::Repeated)
    );
    let snapshot = |runtimes: &[RuntimeEntry]| ProviderInventory {
        observed_at: NOW.into(),
        runtimes: runtimes.to_vec(),
    };
    assert!(matches!(
        snapshot(&twice).validate(),
        Err(CoreError::InvalidState(_))
    ));
    // The same runtime in another generation is another entry.
    assert!(snapshot(&[a, b, runtime("a", 2)]).validate().is_ok());
    assert!(snapshot(&[]).validate().is_ok());
}

/// The check as a plain set of pairs, for comparison.
fn expected(runtimes: &[RuntimeEntry]) -> Option<InventoryRefusal> {
    let bad = |entry: &RuntimeEntry| entry.runtime_id.trim().is_empty() || entry.generation == 0;
    let mut seen = std::collections::HashSet::new();
    if runtimes.iter().any(bad) {
        Some(InventoryRefusal::Entry)
    } else if runtimes
        .iter()
        .any(|entry| !seen.insert((&entry.runtime_id, entry.generation)))
    {
        Some(InventoryRefusal::Repeated)
    } else {
        None
    }
}

#[test]
fn every_short_inventory_agrees_with_a_set_of_pairs() {
    let entries: Vec<_> = ["a", "b", ""]
        .into_iter()
        .flat_map(|id| (0..3).map(move |generation| runtime(id, generation)))
        .collect();
    let mut lists = vec![vec![]];
    let mut checked = 0;
    for _ in 0..=4 {
        for list in &lists {
            assert_eq!(inventory_refusal(NOW, list), expected(list), "{list:?}");
            checked += 1;
        }
        lists = lists
            .iter()
            .flat_map(|list| {
                entries.iter().map(move |entry| {
                    let mut longer = list.clone();
                    longer.push(entry.clone());
                    longer
                })
            })
            .collect();
    }
    assert_eq!(checked, 1 + 9 + 81 + 729 + 6_561);
}

#[test]
fn a_runtime_entry_keeps_its_stored_form() {
    let stored =
        json!({"runtime_id": "a", "generation": 1, "owner_reference": null, "status": "ready"});
    assert_eq!(serde_json::to_value(runtime("a", 1)).unwrap(), stored);
    assert_eq!(
        serde_json::from_value::<RuntimeEntry>(stored.clone()).unwrap(),
        runtime("a", 1)
    );
    for (status, name) in [
        (RuntimeStatus::Starting, "starting"),
        (RuntimeStatus::Ready, "ready"),
        (RuntimeStatus::Unavailable, "unavailable"),
    ] {
        assert_eq!(serde_json::to_value(status).unwrap(), json!(name));
    }
    let mut unknown = stored;
    unknown["extra"] = json!(1);
    assert!(serde_json::from_value::<RuntimeEntry>(unknown).is_err());
}
