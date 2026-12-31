use crate::enforcement::{lowercase_hex, same_bytes};

verus! {

pub open spec fn control_token_format_rule(value: Seq<u8>, valid: bool) -> bool {
    &&& (valid ==> lowercase_hex(value, 64))
    &&& (lowercase_hex(value, 64) ==> valid)
}

pub open spec fn control_exempt_path_rule(path: Seq<u8>, exempt: bool) -> bool {
    let allowed = same_bytes(path, b"/livez"@)
        || same_bytes(path, b"/ready"@)
        || same_bytes(path, b"/readyz"@);
    &&& (allowed ==> exempt)
    &&& (exempt ==> allowed)
}

pub open spec fn single_control_token_rule<'a>(
    first: Option<&'a [u8]>, repeated: bool, selected: Option<&'a [u8]>,
) -> bool {
    &&& (selected is Some <==> first is Some && !repeated)
    &&& (selected is Some ==> selected == first)
}

pub open spec fn runtime_credential_phase_rule(phase: Phase, allowed: bool) -> bool {
    &&& (allowed ==> phase is Credentialed)
    &&& (phase is Credentialed ==> allowed)
}

pub open spec fn unowned_preparation_phase_rule(observed: Option<Phase>, allowed: bool) -> bool {
    &&& (allowed ==> observed == Some(Phase::Installed))
    &&& (observed == Some(Phase::Installed) ==> allowed)
}

pub open spec fn runtime_preparation_gate_rule(request: PreparationRequest, gate: PreparationGate) -> bool {
    match request {
        PreparationRequest::Resources => gate is Observation,
        PreparationRequest::CacheSkillArchive => gate is Preparation,
        PreparationRequest::Other => gate is Credentialed,
    }
}

}
