verus! {

pub open spec fn sandbox_origin_identity(origin: &SandboxOrigin) -> (int, Seq<char>) {
    match origin {
        SandboxOrigin::Manual => (0, Seq::empty()),
        SandboxOrigin::Trigger { launch_id } => (1, launch_id@),
        SandboxOrigin::Lifecycle { operation_id } => (2, operation_id@),
    }
}

pub open spec fn sandbox_origin_equality_rule(
    current: &SandboxOrigin, proposed: &SandboxOrigin, result: bool,
) -> bool {
    result == (sandbox_origin_identity(current) == sandbox_origin_identity(proposed))
}

pub open spec fn sandbox_origin_replay_rule(
    origin: &SandboxOrigin,
    key: Option<(&str, &str)>,
) -> bool {
    match origin {
        SandboxOrigin::Manual => key is None,
        SandboxOrigin::Trigger { launch_id } => {
            &&& key is Some
            &&& key->Some_0.0@ == "trigger"@
            &&& key->Some_0.1@ == launch_id@
        },
        SandboxOrigin::Lifecycle { operation_id } => {
            &&& key is Some
            &&& key->Some_0.0@ == "lifecycle"@
            &&& key->Some_0.1@ == operation_id@
        },
    }
}

pub open spec fn origin_has_control(value: Seq<char>, end: int) -> bool {
    exists|i: int| 0 <= i < end && {
        let code = (#[trigger] value[i]) as u32;
        code < 32 || 127 <= code < 160
    }
}

pub open spec fn origin_has_text(value: Seq<char>, end: int) -> bool {
    exists|i: int| 0 <= i < end && !(#[trigger] value[i]).is_whitespace()
}

pub open spec fn origin_scan(
    full: Seq<char>,
    rest: Seq<char>,
    nonblank: bool,
    controls: bool,
) -> bool {
    let consumed = full.len() - rest.len();
    &&& 0 <= consumed <= full.len()
    &&& rest =~= full.skip(consumed)
    &&& nonblank == origin_has_text(full, consumed)
    &&& controls == origin_has_control(full, consumed)
}

pub open spec fn valid_origin_text_rule(value: Seq<char>, valid: bool) -> bool {
    valid <==> {
        &&& vstd::utf8::encode_utf8(value).len() <= 128
        &&& origin_has_text(value, value.len() as int)
        &&& !origin_has_control(value, value.len() as int)
    }
}

pub open spec fn sandbox_origin_valid_rule(origin: &SandboxOrigin, valid: bool) -> bool {
    match origin {
        SandboxOrigin::Manual => valid,
        SandboxOrigin::Trigger { launch_id } => valid_origin_text_rule(launch_id@, valid),
        SandboxOrigin::Lifecycle { operation_id } => valid_origin_text_rule(operation_id@, valid),
    }
}

} // verus!
