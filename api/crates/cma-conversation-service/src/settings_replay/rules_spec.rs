use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn replay_runtime_rule(expected: RuntimeBinding<'_>, current: RuntimeBinding<'_>, result: bool) -> bool {
    result <==> expected.agent@ == current.agent@
        && expected.conversation@ == current.conversation@
        && expected.generation == current.generation
}

pub open spec fn same_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> #[trigger] left[i] == right[i]
}

pub open spec fn earlier_byte(left: Seq<u8>, right: Seq<u8>, at: int) -> bool {
    0 <= at < left.len() && at < right.len() && left[at] < right[at]
        && same_prefix(left, right, at)
}

pub open spec fn lex_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    (left.len() < right.len() && same_prefix(left, right, left.len() as int))
        || exists|at: int| #[trigger] earlier_byte(left, right, at)
}

pub open spec fn replay_lease_rule(holder: &str, fence: u64, at: &[u8], lease: Option<WorkerLease<'_>>, result: bool) -> bool {
    result <==> match lease {
        None => false,
        Some(observed) => holder@ == observed.holder@ && fence == observed.fence
            && lex_before(at@, observed.expires_at@),
    }
}

pub open spec fn prompt_equal(expected: Option<&str>, current: Option<&str>) -> bool {
    (expected is None && current is None)
        || (expected is Some && current is Some && expected->Some_0@ == current->Some_0@)
}

pub open spec fn replay_settings_rule(expected: Option<SettingFields<'_>>, current: Option<SettingFields<'_>>, result: bool) -> bool {
    result <==> match (expected, current) {
        (None, None) => true,
        (Some(expected), Some(current)) => expected.model@ == current.model@
            && expected.effort == current.effort && expected.permission == current.permission
            && prompt_equal(expected.prompt, current.prompt),
        _ => false,
    }
}

pub open spec fn replay_operation_rule(
    owner_current: bool, status: AgentStatus, stop: bool, settled: bool, active: Option<u64>,
    sequence: u64, generation: u64, operation: Option<ReplayOperation>, result: bool,
) -> bool {
    result <==> owner_current && status is Ready && !stop && settled && active is None
        && operation is Some && operation->Some_0.sequence == sequence && operation->Some_0.generation == generation
}


pub open spec fn changed_system_prompt_rule(current: Option<&str>, requested: Option<&str>, result: bool) -> bool {
    result <==> !prompt_equal(current, requested)
}


pub open spec fn settings_prompt_support_rule(reply: Option<bool>, result: bool) -> bool {
    result <==> reply == Some(true)
}

}
