verus! {

use crate::writer::publication_target_result;

pub open spec fn workspace_runtime_pin_result(
    generation: Option<u64>, high_water: u64, boot: Option<&str>,
    result: Option<WorkspaceRuntimePin<'_>>,
) -> bool {
    let admissible = high_water > 0 && generation == Some(high_water)
        && boot is Some && boot->Some_0@.len() > 0;
    &&& (result is Some <==> admissible)
    &&& (result is Some ==> result->Some_0.generation == high_water
        && result->Some_0.boot@ == boot->Some_0@)
}

pub open spec fn memory_workspace_pin_result(
    pinned: Option<PublicationTarget<'_>>, proposed: PublicationTarget<'_>, phase: OpExecPhase,
    now_ms: i64, deadline_ms: i64, result: bool,
) -> bool {
    result <==> publication_target_result(pinned, proposed, true)
        || (pinned is None && phase is Executing && now_ms < deadline_ms)
}

}
