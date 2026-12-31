use cma_sandbox_contract::runtime::runtime_state_is_running;

verus! {

pub open spec fn hosted_runtime_identity_rule(
    observed: HostedRuntimeIdentity<'_>,
    expected: HostedRuntimeIdentity<'_>,
    lifecycle: &RuntimeLifecycle,
    result: Option<HostedRuntimeMismatch>,
) -> bool {
    let handle = observed.handle@ == expected.handle@;
    let sandbox = observed.sandbox@ == expected.sandbox@;
    let generation = observed.generation == expected.generation;
    let image = observed.image@ == expected.image@;
    let spec = observed.spec@ == expected.spec@;
    let contract = observed.contract@ == expected.contract@;
    let running = runtime_state_is_running(vstd::utf8::encode_utf8(lifecycle.state@));
    &&& (result == Some(HostedRuntimeMismatch::Handle)) == !handle
    &&& (result == Some(HostedRuntimeMismatch::Sandbox)) == (handle && !sandbox)
    &&& (result == Some(HostedRuntimeMismatch::Generation)) == (handle && sandbox && !generation)
    &&& (result == Some(HostedRuntimeMismatch::Image)) == (handle && sandbox && generation && !image)
    &&& (result == Some(HostedRuntimeMismatch::Spec)) == (handle && sandbox && generation && image && !spec)
    &&& (result == Some(HostedRuntimeMismatch::Contract)) == (handle && sandbox && generation && image && spec && !contract)
    &&& (result == Some(HostedRuntimeMismatch::Lifecycle)) == (handle && sandbox && generation && image && spec && contract && !running)
    &&& (result is None) == (handle && sandbox && generation && image && spec && contract && running)
}

pub open spec fn hosted_identity_label_rule(mismatch: HostedRuntimeMismatch, label: &str) -> bool {
    label@ == match mismatch {
        HostedRuntimeMismatch::Handle => "handle"@,
        HostedRuntimeMismatch::Sandbox => "sandbox"@,
        HostedRuntimeMismatch::Generation => "generation"@,
        HostedRuntimeMismatch::Image => "image"@,
        HostedRuntimeMismatch::Spec => "spec"@,
        HostedRuntimeMismatch::Contract => "contract"@,
        HostedRuntimeMismatch::Lifecycle => "lifecycle"@,
    }
}

}
