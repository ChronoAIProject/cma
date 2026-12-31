use cma_sandbox_adapter::attachment_upload_policy::AttachmentHomeMode;
use cma_sandbox_adapter::context_policy::{
    context_refresh_home, generic_inspection_path, native_inspection_home, native_inspection_path,
    retained_context_tool_binding, GenericInspectionPath, NativeInspectionPath,
};
use vstd::prelude::*;

verus! {

pub fn check_native_inspection_home(home: Option<(u64, AttachmentHomeMode)>) {
    let observed = native_inspection_home(home);
    let absent = native_inspection_home::<u64>(None);
    let legacy = native_inspection_home(Some((7, AttachmentHomeMode::Legacy)));
    let empty = native_inspection_home(Some((7, AttachmentHomeMode::Empty)));
    let full = native_inspection_home(Some((7, AttachmentHomeMode::Full)));
    let ghost expected = if home is Some && (home->Some_0.1 is Empty || home->Some_0.1 is Full) {
        Some(home->Some_0.0)
    } else {
        None
    };
    assert(observed == expected && absent is None && legacy is None && empty == Some(7) && full == Some(7)); // checks native_inspection_home_rule with check_native_inspection_home in hosted_context::native_and_refresh_choose_the_original_home_layout
}

pub fn check_context_refresh_home(home: Option<(u64, AttachmentHomeMode)>) {
    let observed = context_refresh_home(home);
    let absent = context_refresh_home::<u64>(None);
    let legacy = context_refresh_home(Some((7, AttachmentHomeMode::Legacy)));
    let empty = context_refresh_home(Some((7, AttachmentHomeMode::Empty)));
    let full = context_refresh_home(Some((7, AttachmentHomeMode::Full)));
    let ghost expected = if home is Some && home->Some_0.1 is Full {
        Some(home->Some_0.0)
    } else {
        None
    };
    assert(observed == expected && absent is None && legacy is None && empty is None && full == Some(7)); // checks context_refresh_home_rule with check_context_refresh_home in hosted_context::native_and_refresh_choose_the_original_home_layout
}

pub fn check_retained_context_tool_binding(source: Option<u64>, binding: Option<u64>) {
    let observed = retained_context_tool_binding(source, binding);
    let complete = retained_context_tool_binding(Some(3u64), Some(7u64));
    let missing_source = retained_context_tool_binding(None::<u64>, Some(7u64));
    let missing_binding = retained_context_tool_binding(Some(3u64), None::<u64>);
    let absent = retained_context_tool_binding(None::<u64>, None::<u64>);
    let ghost expected = match (source, binding) {
        (Some(source), Some(binding)) => Some((source, binding)),
        _ => None,
    };
    assert(observed == expected && complete == Some((3, 7)) && missing_source is None && missing_binding is None && absent is None); // checks retained_context_tool_binding_rule with check_retained_context_tool_binding in hosted_context::retains_only_the_original_complete_tool_binding
}

pub fn check_native_inspection_path(observation: Option<u64>, prepared: u64, consolidate: bool) {
    let observed = native_inspection_path(observation, prepared, consolidate);
    let hit = native_inspection_path(Some(3u64), 7u64, true);
    let miss = native_inspection_path(None::<u64>, 7u64, true);
    let ordinary = native_inspection_path(None::<u64>, 7u64, false);
    let ghost expected = if observation is Some {
        NativeInspectionPath::Observed(observation->Some_0, prepared)
    } else if consolidate {
        NativeInspectionPath::Consolidated(prepared)
    } else {
        NativeInspectionPath::Generic
    };
    assert(observed == expected && hit == NativeInspectionPath::Observed(3, 7) && miss == NativeInspectionPath::Consolidated(7) && ordinary is Generic); // checks native_inspection_path_rule with check_native_inspection_path in hosted_context::inspection_preserves_native_admission_and_fallback_order
}

pub fn check_generic_inspection_path(observation: Option<u64>, home: Option<u64>) {
    let observed = generic_inspection_path(observation, home);
    let hit = generic_inspection_path(Some(3u64), Some(7u64));
    let no_home = generic_inspection_path(Some(3u64), None::<u64>);
    let miss = generic_inspection_path(None::<u64>, Some(7u64));
    let ghost expected = if observation is Some && home is Some {
        GenericInspectionPath::WithStatus(observation->Some_0)
    } else if observation is Some {
        GenericInspectionPath::WithoutStatus(observation->Some_0)
    } else {
        GenericInspectionPath::Missing
    };
    assert(observed == expected && hit == GenericInspectionPath::WithStatus(3) && no_home == GenericInspectionPath::WithoutStatus(3) && miss is Missing); // checks generic_inspection_path_rule with check_generic_inspection_path in hosted_context::inspection_preserves_native_admission_and_fallback_order
}

}
