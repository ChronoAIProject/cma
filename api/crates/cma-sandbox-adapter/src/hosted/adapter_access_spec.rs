use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn runtime_scope_rule(stored: (&str, u64), request: (&str, u64), result: bool) -> bool {
    result == (stored.0@ == request.0@ && stored.1 == request.1)
}

pub open spec fn access_readiness_rule(enabled: bool, observed: &str, requested: &str, credentials: bool, restoring: bool, result: Readiness) -> bool {
    let live = observed@ == requested@ && credentials && !restoring;
    &&& (result is Ready) == (enabled && live)
    &&& (result is Stale) == (enabled && !live)
    &&& (result is Unsupported) == !enabled
}

pub open spec fn file_budget_rule(requested: u64, limit: u64, result: bool) -> bool {
    result == (1 <= requested <= limit)
}

pub open spec fn file_target_rule(path: &str, result: bool) -> bool {
    result == (path@.len() > 0)
}

pub open spec fn file_hex(b: u8) -> bool {
    48 <= b <= 57 || 65 <= b <= 70 || 97 <= b <= 102
}

pub open spec fn file_compare_digest_rule(expected: Option<&str>, result: bool) -> bool {
    result == match expected {
        None => true,
        Some(text) => text.spec_bytes().len() == 64
            && forall |i: int| 0 <= i < text.spec_bytes().len() ==> file_hex(#[trigger] text.spec_bytes()[i]),
    }
}

pub open spec fn workspace_lineage_rule(expected:&str,returned:&str,result:bool)->bool {
    result == (expected@ == returned@)
}

pub open spec fn purge_slot_rule(requested:&str,returned:&str,result:bool)->bool{
    result == (requested@ == returned@)
}
pub open spec fn stopped_slot_rule(requested:&str,returned:&str,live:u32,result:bool)->bool{
    result == (requested@ == returned@ && live == 0)
}
pub open spec fn restart_lineage_rule(expected:(&str,&str),actual:(&str,&str),result:bool)->bool{
    result == (expected.0@ == actual.0@ && expected.1@ == actual.1@)
}
pub open spec fn context_recovery_rule(sequence:Option<u64>,prompt:bool,result:bool)->bool{
    result == (sequence is None || (!prompt && sequence->Some_0>0))
}
pub open spec fn attachment_scope_rule(session:&str,requested:Option<&str>,fence:u64,result:bool)->bool{
    result == (fence>0 && (requested is None || requested->Some_0@ == session@))
}
pub open spec fn attachment_receipt_rule(session:&str,observed:Option<&str>,result:bool)->bool{
    result == (observed is Some && observed->Some_0@ == session@)
}
pub open spec fn conversation_size_rule(size:usize,result:bool)->bool{
    result == (1 <= size <= 512)
}

pub open spec fn retained_successor_rule(previous: &str, next: &str, old: u64, new: u64, credential: bool, directory: bool, volume: bool, result: bool) -> bool {
    result == (old < new && previous@ == next@ && volume && credential && directory)
}

pub open spec fn cache_attachment_rule(observed: Option<(bool, bool)>, adopting: bool, result: CacheAttachment) -> bool {
    let same = observed is Some && observed->Some_0.0;
    let replace = observed is Some && !same && adopting && observed->Some_0.1;
    &&& (result is Insert) == (observed is None || replace)
    &&& (result is Keep) == same
    &&& (result is Refuse) == (observed is Some && !same && !replace)
}

pub open spec fn transition_identity_rule(runtime: &str, admitted: &str, generation: u64, expected: u64, action_matches: bool, controller: &str, version: &str, result: bool) -> bool {
    result == (controller@.len() > 0 && version@.len() > 0 && action_matches && generation == expected && runtime@ == admitted@)
}

pub open spec fn transition_successor_rule(before: u64, after: u64, allowed: bool, result: bool) -> bool {
    result == (allowed && before < after)
}

pub open spec fn finality_scope_rule(same_receipt: bool, expected: &str, actual: &str, result: bool) -> bool {
    result == (expected@ == actual@ && same_receipt)
}

pub open spec fn retirement_home_rule<T>(home: Option<T>, result: Result<T, &'static str>) -> bool {
    result == match home {
        Some(original) => Ok(original),
        None => Err("retirement requires the original home"),
    }
}

pub open spec fn retirement_target_rule(requested: &str, receiver: &str, result: bool) -> bool {
    result == (receiver@ == requested@)
}

pub open spec fn suspend_evidence_rule(runtime: &str, admitted: &str, observed: &str, expected: &str, controller: Option<&str>, owner: &str, result: bool) -> bool {
    result == (controller is Some && controller->Some_0@ == owner@ && observed@ == expected@ && runtime@ == admitted@)
}

pub open spec fn retained_image_rule(expected:u64,target:&str,generation:u64,image:Option<&str>,result:bool)->bool{
    result == (generation == expected && image is Some && target@ == image->Some_0@)
}

pub open spec fn archive_echo_rule(expected:&str,actual:&str,result:bool)->bool{
    result == (actual@ == expected@)
}
}
