verus! {

pub open spec fn completion_envelope_rule(complete: bool, version: u64, session: &str, expected: &str, challenge: &str, sent: &str, digest: &str, target: &str, generation: u64,result:bool)->bool {
    result == (generation < 9_007_199_254_740_992 && version == 1 && complete && target@ == digest@ && sent@ == challenge@ && expected@ == session@)
}

pub open spec fn completion_owner_rule(old: (&str, &str, &str, &str, u64), next: (&str, &str, &str, &str, u64),result:bool)->bool {
    result == (next.4 == old.4 && next.2@ == old.2@ && next.3@ == old.3@ && next.0@ == old.0@ && next.1@ == old.1@)
}

pub open spec fn current_scope_rule(version: u64, challenge: &str, sent: &str, count: usize,result:bool)->bool {
    result == (count < 33 && sent@ == challenge@ && version == 1)
}

pub open spec fn current_width_rule(bytes: usize, digest: usize,result:bool)->bool {
    result == (digest == 67 && 1 <= bytes <= 256)
}

pub open spec fn digest_depth_rule(depth: usize, numeric: bool,result:bool)->bool {
    result == (!numeric && depth < 65)
}

pub open spec fn digest_room_rule(consumed: usize, extra: usize,result:bool)->bool {
    result == (consumed as int + extra as int <= 65_536)
}

pub open spec fn output_continuity_rule(expected: u128, observed: u128, previous: Option<u64>, cursor: u64,result:bool)->bool {
    result == (expected == observed && 0 < cursor && (previous is None || previous->Some_0 + 1 == cursor))
}

pub open spec fn acknowledged_cursor_rule(published: u64, receipt: u64,result:bool)->bool {
    result == (published < receipt)
}

pub open spec fn output_startup_rule(used: usize, incoming: usize, budget: usize,result:bool)->bool {
    result == (used as int + incoming as int <= budget || budget == usize::MAX)
}

pub open spec fn active_prompt_rule(active: Option<&str>, observed: &str,result:bool)->bool {
    result == (active is Some && active->Some_0@ == observed@)
}

pub open spec fn permission_transport_rule(sequence: u64, busy: bool,result:bool)->bool {
    result == (!busy && sequence > 0)
}

pub open spec fn retained_restore_rule(code: Option<i64>,result:bool)->bool {
    result == (code is Some && code->Some_0 == -32601)
}

pub open spec fn session_reply_rule(expected: &str, observed: Option<Option<&str>>,result:bool)->bool {
    result == (observed is None || (observed->Some_0 is Some && observed->Some_0->Some_0@ == expected@))
}

pub open spec fn turn_scope_rule(evidence: bool, scoped: bool,result:bool)->bool {
    result == (!(!scoped && !evidence))
}

pub open spec fn route_session_rule(active: &str, requested: &str,result:bool)->bool {
    result == (requested@ == active@)
}

pub open spec fn permission_reply_rule(locator: bool, waiter: bool,result:bool)->bool {
    result == (!(waiter || !locator))
}

pub open spec fn prompt_restore_rule(expected: &str, active: Option<&str>, has_stream: bool, requested: Option<&str>, owner: &str,result:bool)->bool {
    result == (requested is Some && active is Some && active->Some_0@ == expected@ && owner@ == requested->Some_0@ && has_stream)
}

pub open spec fn resume_admission_rule(prompt: bool, retained: bool,result:bool)->bool {
    result == (prompt ==> retained)
}

pub open spec fn subscription_output_rule(required: bool, stream: bool,result:bool)->bool {
    result == (required ==> stream)
}

pub open spec fn budget_class_rule(cancel: bool, permission: bool,result:bool)->bool {
    result == (!( !cancel && !permission ))
}

pub open spec fn output_capability_rule(version: u32, stream: u128, result: bool) -> bool {
    result == (version == 1 && stream > 0)
}
}
