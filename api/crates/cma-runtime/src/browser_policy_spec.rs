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

}
