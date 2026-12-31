use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn scope_equal_rule(saved: (u8, &str, &str), requested: (u8, &str, &str), result: bool) -> bool {
    result <==> saved.0 == requested.0 && saved.1@ == requested.1@ && saved.2@ == requested.2@
}

pub open spec fn permit_open_rule(action: &str, saved: &str, requested: &str, origin: u64, requested_origin: u64, held: (u8, &str, &str), target: (u8, &str, &str), result: bool) -> bool {
    result <==> action@ == "open_agent_complete"@ && saved@ == requested@ && origin == requested_origin && held.0 == target.0 && held.1@ == target.1@ && held.2@ == target.2@
}

pub open spec fn removal_barrier_rule(workspace: Option<&str>, requested: &str, action: &str, descendants: i64, home: bool, parents: [i64; 2], result: Option<i64>) -> bool {
    (result is Some <==> workspace is Some && workspace->Some_0@ == requested@ && action@ == "remove_workspace"@ && descendants == 1 && home) && (result is Some ==> result->Some_0 == parents@[0])
}

pub open spec fn permit_generation_rule(held: [u8; 8], current: [u8; 8], result: bool) -> bool {
    result <==> (forall|i: int| 0 <= i < 8 ==> #[trigger] held@[i] == current@[i])
}

pub open spec fn permit_current_rule(current: u64, accepted: u64, result: bool) -> bool {
    result <==> current <= accepted && accepted <= current
}

pub open spec fn permit_store_rule(observed: &[u8], held: &[u8], result: bool) -> bool {
    result <==> crate::enforcement::same_bytes(observed@, held@)
}

pub open spec fn permit_parents_rule(observed: [i64; 2], held: [i64; 2], result: bool) -> bool {
    result <==> observed@[0] == held@[0] && observed@[1] == held@[1]
}

pub open spec fn trash_history_rule(action: &str, result: bool) -> bool {
    result <==> action@ == "remove_workspace"@
}

pub open spec fn process_generation_rule(home_bound: bool, generation: u64, result: u64) -> bool {
    (home_bound ==> result == generation) && (!home_bound ==> result == 0)
}

pub open spec fn process_filter_rule(length: usize, result: bool) -> bool {
    result <==> !(length > 65536)
}

pub open spec fn prepared_fence_rule(fence: u64, result: bool) -> bool {
    result <==> fence > 0
}

pub open spec fn prepared_state_rule(state: i64, saved: Option<&str>, boot: &str, result: bool) -> bool {
    result <==> state == 2 && saved is Some && saved->Some_0@ == boot@
}

pub open spec fn prepared_latest_rule(newest: Option<&str>, open: &str, result: bool) -> bool {
    result <==> newest is Some && newest->Some_0@ == open@
}

pub open spec fn prepared_epoch_rule(state: i64, saved: Option<&str>, boot: &str, recorded: [i64; 2], live: [i64; 2], receipt: &[u8], expected: &[u8], newest: Option<&str>, open: &str, result: bool) -> bool {
    result <==> state == 2 && saved is Some && saved->Some_0@ == boot@ && recorded@[0] == live@[0] && recorded@[1] == live@[1] && crate::enforcement::same_bytes(receipt@, expected@) && newest is Some && newest->Some_0@ == open@
}
}
