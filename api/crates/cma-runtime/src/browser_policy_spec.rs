use crate::enforcement::same_bytes;

verus! {

pub open spec fn browser_runtime_rule(
    sandbox: Seq<u8>, runtime_sandbox: Seq<u8>, generation: u64, runtime_generation: u64,
    boot: Seq<u8>, runtime_boot: Seq<u8>, accepted: bool,
) -> bool {
    let identity = same_bytes(sandbox, runtime_sandbox) && generation == runtime_generation
        && same_bytes(boot, runtime_boot);
    &&& (accepted ==> identity)
    &&& (identity ==> accepted)
}

pub open spec fn browser_launch_rule(agent_present: bool, active_browsers: usize, action: BrowserLaunch) -> bool {
    &&& (!agent_present ==> action is AgentAbsent)
    &&& (agent_present && active_browsers > 0 ==> action is Capacity)
    &&& (agent_present && active_browsers == 0 ==> action is Start)
}

pub open spec fn browser_eviction_rule(transport_closed: bool, disable: bool, completed: bool, remove: bool) -> bool {
    &&& (remove ==> transport_closed || (disable && completed))
    &&& (transport_closed ==> remove)
    &&& (disable && completed ==> remove)
}

pub open spec fn browser_start_rule(enable: bool, has_instance: bool, start: bool) -> bool {
    &&& (start ==> enable && !has_instance)
    &&& (enable && !has_instance ==> start)
}

pub open spec fn browser_reply_remaining_rule(buffered: u64, remaining: u64) -> bool {
    &&& (buffered <= 360_000 ==> remaining as int + buffered as int == 360_000)
    &&& (buffered >= 360_000 ==> remaining == 0)
}

pub open spec fn browser_reply_rule(expected: u64, actual: u64, action: BrowserReply) -> bool {
    &&& (actual < expected ==> action is IgnoreOlder)
    &&& (actual == expected ==> action is Current)
    &&& (actual > expected ==> action is Refuse)
}

pub open spec fn browser_mediator_code_rule(error: Seq<u8>, code: &str) -> bool {
    let conflict = same_bytes(error, b"browser_control_conflict"@)
        || same_bytes(error, b"browser_operation_unknown"@);
    let identity = same_bytes(error, b"browser_identity"@);
    let invalid = same_bytes(error, b"browser_control_invalid"@)
        || same_bytes(error, b"browser_input_invalid"@);
    &&& (conflict ==> code == "browser_control_conflict")
    &&& (identity ==> code == "browser_identity")
    &&& (invalid ==> code == "browser_control_invalid")
    &&& (!conflict && !identity && !invalid ==> code == "browser_disconnected")
}

pub open spec fn browser_directory_identity_rule(
    state_root: &str, boot: &str, agent: &str, identity: Seq<char>,
) -> bool {
    identity =~= state_root@ + "\0"@ + boot@ + "\0"@ + agent@
}

pub open spec fn browser_search_path_rule(configured: Option<&str>, path: &str) -> bool {
    match configured {
        Some(original) => path@ == original@,
        None => path@ == "/usr/local/bin:/usr/bin:/bin"@,
    }
}

pub open spec fn browser_process_group_rule(child: Option<u32>, target: Option<i32>) -> bool {
    match child {
        Some(pid) if pid <= i32::MAX as u32 =>
            target is Some && target.unwrap() as int == -(pid as int),
        _ => target is None,
    }
}

pub open spec fn browser_control_identity_rule(
    agent_id: &str, boot_id: &str, context_id: Option<&str>,
    identity: Option<BrowserControlIdentity<'_>>,
) -> bool {
    match (context_id, identity) {
        (Some(context), Some(receipt)) => {
            &&& receipt.agent_id@ == agent_id@
            &&& receipt.boot_id@ == boot_id@
            &&& receipt.context_id@ == context@
        },
        (None, None) => true,
        _ => false,
    }
}

}
