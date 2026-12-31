use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn history_feature_rule(allowed: bool, reason: &str, result: FeatureDecision) -> bool {
    &&& result.scope@ == "agent_turn_history"@
    &&& !result.writable
    &&& if allowed {
        result.visibility is Available && result.reason@ == reason@
    } else {
        result.visibility is Forbidden && result.reason@ == "view_history_required"@
    }
}

pub open spec fn unsupported_feature_rule(result: FeatureDecision) -> bool {
    &&& result.visibility is Unsupported
    &&& result.reason@ == "not_supported_by_contract"@
    &&& result.scope@ == "none"@
    &&& !result.writable
}

pub open spec fn generation_place(position: int) -> int {
    if position == 0 { 1 }
    else if position == 1 { 0x100 }
    else if position == 2 { 0x1_0000 }
    else if position == 3 { 0x100_0000 }
    else if position == 4 { 0x1_0000_0000 }
    else if position == 5 { 0x100_0000_0000 }
    else if position == 6 { 0x1_0000_0000_0000 }
    else { 0x100_0000_0000_0000 }
}

pub open spec fn generation_bytes(generation: u64) -> Seq<u8> {
    Seq::new(8, |index: int| ((generation as int / generation_place(7 - index)) % 256) as u8)
}

pub open spec fn known_runtime(runtime: Option<RuntimeIncarnationFields>) -> bool {
    runtime matches Some(fields) && fields.boot is Some && fields.generation is Some
}

pub open spec fn environment_digest_input_rule(
    agent: &str, runtime: Option<RuntimeIncarnationFields>, result: Option<EnvironmentDigestInput>,
) -> bool {
    &&& result is Some <==> known_runtime(runtime)
    &&& result matches Some(input) ==> {
        &&& input.prefix@ == b"cma-agent-environment-v1\0"@
        &&& input.agent@ == agent.spec_bytes()
        &&& input.separator@ =~= seq![0u8]
        &&& input.generation@ =~= generation_bytes(runtime->0.generation->0)
        &&& input.boot@ == runtime->0.boot->0.spec_bytes()
    }
}

}
