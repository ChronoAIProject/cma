use super::attachment_upload_policy::AttachmentHomeMode;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("context_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_inspection_home_rule(home, result)))]
pub fn native_inspection_home<Home>(home: Option<(Home, AttachmentHomeMode)>) -> Option<Home> {
    match home {
        Some((home, AttachmentHomeMode::Empty | AttachmentHomeMode::Full)) => Some(home),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_refresh_home_rule(home, result)))]
pub fn context_refresh_home<Home>(home: Option<(Home, AttachmentHomeMode)>) -> Option<Home> {
    match home {
        Some((home, AttachmentHomeMode::Full)) => Some(home),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_context_tool_binding_rule(source, binding, result)))]
pub fn retained_context_tool_binding<Source, Binding>(
    source: Option<Source>,
    binding: Option<Binding>,
) -> Option<(Source, Binding)> {
    match (source, binding) {
        (Some(source), Some(binding)) => Some((source, binding)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeInspectionPath<Inspection, Prepared> {
    Observed(Inspection, Prepared),
    Consolidated(Prepared),
    Generic,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_inspection_path_rule(observation, prepared, consolidated, result)))]
pub fn native_inspection_path<Inspection, Prepared>(
    observation: Option<Inspection>,
    prepared: Prepared,
    consolidated: bool,
) -> NativeInspectionPath<Inspection, Prepared> {
    match observation {
        Some(observation) => NativeInspectionPath::Observed(observation, prepared),
        None if consolidated => NativeInspectionPath::Consolidated(prepared),
        None => NativeInspectionPath::Generic,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GenericInspectionPath<Observation> {
    Missing,
    WithoutStatus(Observation),
    WithStatus(Observation),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generic_inspection_path_rule(observation, home, result)))]
pub fn generic_inspection_path<Observation, Home>(
    observation: Option<Observation>,
    home: Option<Home>,
) -> GenericInspectionPath<Observation> {
    match (observation, home) {
        (Some(observation), Some(_)) => GenericInspectionPath::WithStatus(observation),
        (Some(observation), None) => GenericInspectionPath::WithoutStatus(observation),
        (None, _) => GenericInspectionPath::Missing,
    }
}
