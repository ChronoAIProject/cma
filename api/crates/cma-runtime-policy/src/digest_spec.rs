use crate::registry::{active_catalog, key_name, key_owner};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn written(sink: &ByteSink) -> Seq<u8> {
    sink.0@
}

pub open spec fn appended(before: Seq<u8>, after: Seq<u8>, bytes: Seq<u8>) -> bool {
    after =~= before + bytes
}


pub open spec fn scope_bytes(scope: Scope) -> Seq<u8> {
    if scope is AgentManager { "agent_manager".spec_bytes() } else { "event_gateway".spec_bytes() }
}

pub open spec fn registry_record(key: RuntimeSwitchKey) -> Seq<u8> {
    let enabled = key is SandboxDetailTimings || key is OutboundMessages;
    key_name(key).spec_bytes() + seq![9u8] + scope_bytes(key_owner(key)) + seq![9u8]
        + (if enabled { b"true"@ } else { b"false"@ }) + seq![9u8]
        + (if key is OutboundMessages { "deny_new_when_stale".spec_bytes() }
            else { "hold_last_valid".spec_bytes() }) + seq![10u8]
}

pub open spec fn registry_record_appended(before: Seq<u8>, after: Seq<u8>, key: RuntimeSwitchKey) -> bool {
    after =~= before + registry_record(key)
}

pub open spec fn registry_header() -> Seq<u8> {
    b"cma-runtime-switch-registry-v1\n"@
}

pub open spec fn registry_records(keys: Seq<RuntimeSwitchKey>, count: int) -> Seq<u8>
    decreases count
{
    if count <= 0 { Seq::empty() } else {
        registry_records(keys, count - 1) + registry_record(keys[count - 1])
    }
}

pub open spec fn registry_stream(before: Seq<u8>, after: Seq<u8>) -> bool {
    after =~= before + b"cma-runtime-switch-registry-v1\n"@ + registry_records(active_catalog(), active_catalog().len() as int)
}

pub open spec fn projection_record(entry: (RuntimeSwitchKey, bool)) -> Seq<u8> {
    key_name(entry.0).spec_bytes() + seq![if entry.1 { 1u8 } else { 0u8 }]
}

pub open spec fn projection_record_appended(
    before: Seq<u8>, after: Seq<u8>, entry: (RuntimeSwitchKey, bool),
) -> bool {
    after =~= before + projection_record(entry)
}

pub open spec fn projection_header(scope: Scope, defaults: &str) -> Seq<u8> {
    b"cma-runtime-switch-projection-v1\n"@ + scope_bytes(scope) + defaults.spec_bytes()
}

pub open spec fn projection_records(entries: Seq<(RuntimeSwitchKey, bool)>, count: int) -> Seq<u8>
    decreases count
{
    if count <= 0 { Seq::empty() } else {
        projection_records(entries, count - 1) + projection_record(entries[count - 1])
    }
}

pub open spec fn projection_stream(
    before: Seq<u8>, after: Seq<u8>, scope: Scope, defaults: &str,
    entries: Seq<(RuntimeSwitchKey, bool)>,
) -> bool {
    after =~= before + b"cma-runtime-switch-projection-v1\n"@ + scope_bytes(scope)
        + defaults.spec_bytes() + projection_records(entries, entries.len() as int)
}

}
