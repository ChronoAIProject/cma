//! A stored enum name is read in every form that the derived reader accepted.

use cma_core_store::{
    agent_log_storage::publication_admission::{AdmissionKind, GateName},
    stale_turns::{rules::Lane, scan::Position},
};
use mongodb::bson::{self, doc, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

/// The derived enums that stored these names before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DerivedLane {
    InProgress,
    WaitingAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DerivedKind {
    Activation,
    Rollover,
    CapacityRecovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum DerivedGate {
    #[serde(rename = "agent_log_segments_v1")]
    Segments,
    #[serde(rename = "agent_log_capacity_recovery_v1")]
    CapacityRecovery,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Field<T> {
    lane: T,
}

fn forms(names: &[&str]) -> Vec<Bson> {
    let mut forms = vec![
        Bson::Null,
        Bson::Int32(0),
        Bson::Int64(1),
        Bson::Boolean(true),
        doc! {}.into(),
        vec![Bson::from("in_progress")].into(),
    ];
    for name in names.iter().chain(&["", "other", "InProgress", "Segments"]) {
        forms.push((*name).into());
        forms.push(format!("{name} ").into());
        for content in [Bson::Null, Bson::Int32(1), doc! {"a": 1}.into()] {
            forms.push(doc! {*name: content}.into());
        }
        forms.push(doc! {*name: null, "second": null}.into());
    }
    forms
}

fn read<T: DeserializeOwned>(form: &Bson) -> [Option<T>; 2] {
    let row = doc! {"lane": form.clone()};
    let bytes = bson::serialize_to_vec(&row).unwrap();
    let parsed: Result<Field<T>, _> = bson::deserialize_from_document(row);
    let raw: Result<Field<T>, _> = bson::deserialize_from_slice(&bytes);
    [
        parsed.ok().map(|field| field.lane),
        raw.ok().map(|field| field.lane),
    ]
}

#[test]
fn stored_names_keep_both_forms_of_the_derived_reader() {
    let mut read_as_document = 0;
    for form in forms(&["in_progress", "waiting_action"]) {
        let old = read::<DerivedLane>(&form);
        let new = bson::deserialize_from_document::<Position>(doc! {"lane": form.clone()})
            .ok()
            .map(|position| position.lane);
        let old_lane = old[0].map(|lane| match lane {
            DerivedLane::InProgress => Lane::InProgress,
            DerivedLane::WaitingAction => Lane::WaitingAction,
        });
        assert_eq!(new, old_lane, "{form}");
        read_as_document += usize::from(new.is_some() && form.as_document().is_some());
    }
    assert!(read_as_document >= 4);
    for form in forms(&["activation", "rollover", "capacity_recovery"]) {
        let old = read::<DerivedKind>(&form).map(|kind| kind.map(|kind| kind as u8));
        let new = read::<AdmissionKind>(&form).map(|kind| kind.map(|kind| kind as u8));
        assert_eq!(new, old, "{form}");
    }
    for form in forms(&["agent_log_segments_v1", "agent_log_capacity_recovery_v1"]) {
        let old = read::<DerivedGate>(&form).map(|gate| gate.map(|gate| gate as u8));
        let new = read::<GateName>(&form).map(|gate| gate.map(|gate| gate as u8));
        assert_eq!(new, old, "{form}");
    }
}

fn stored<T: Serialize>(lane: T) -> Document {
    bson::serialize_to_document(&Field { lane }).unwrap()
}

#[test]
fn stored_names_are_written_as_before() {
    for (new, old) in [
        (AdmissionKind::Activation, DerivedKind::Activation),
        (AdmissionKind::Rollover, DerivedKind::Rollover),
        (
            AdmissionKind::CapacityRecovery,
            DerivedKind::CapacityRecovery,
        ),
    ] {
        assert_eq!(stored(new), stored(old));
    }
    for (new, old) in [
        (GateName::Segments, DerivedGate::Segments),
        (GateName::CapacityRecovery, DerivedGate::CapacityRecovery),
    ] {
        assert_eq!(stored(new), stored(old));
    }
}
