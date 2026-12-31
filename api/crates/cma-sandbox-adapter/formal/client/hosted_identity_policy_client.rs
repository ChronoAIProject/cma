use cma_sandbox_adapter::hosted_identity_policy::{
    hosted_identity_label, hosted_runtime_mismatch, HostedRuntimeIdentity, HostedRuntimeMismatch,
};
use cma_sandbox_contract::runtime::{runtime_state_is_running, RuntimeLifecycle};
use vstd::prelude::*;

verus! {

pub fn check_hosted_runtime_mismatch(
    observed: HostedRuntimeIdentity<'_>,
    expected: HostedRuntimeIdentity<'_>,
    lifecycle: &RuntimeLifecycle,
) {
    let result = hosted_runtime_mismatch(observed, expected, lifecycle);
    let ghost fields = seq![
        observed.handle@ == expected.handle@,
        observed.sandbox@ == expected.sandbox@,
        observed.generation == expected.generation,
        observed.image@ == expected.image@,
        observed.spec@ == expected.spec@,
        observed.contract@ == expected.contract@,
        runtime_state_is_running(vstd::utf8::encode_utf8(lifecycle.state@)),
    ];
    let ghost index = match result {
        Some(HostedRuntimeMismatch::Handle) => 0u8,
        Some(HostedRuntimeMismatch::Sandbox) => 1u8,
        Some(HostedRuntimeMismatch::Generation) => 2u8,
        Some(HostedRuntimeMismatch::Image) => 3u8,
        Some(HostedRuntimeMismatch::Spec) => 4u8,
        Some(HostedRuntimeMismatch::Contract) => 5u8,
        Some(HostedRuntimeMismatch::Lifecycle) => 6u8,
        None => 7u8,
    };
    let ghost exact = (index == 0 ==> !fields[0])
        && (index == 1 ==> fields[0] && !fields[1])
        && (index == 2 ==> fields[0] && fields[1] && !fields[2])
        && (index == 3 ==> fields[0] && fields[1] && fields[2] && !fields[3])
        && (index == 4 ==> fields[0] && fields[1] && fields[2] && fields[3] && !fields[4])
        && (index == 5 ==> fields[0] && fields[1] && fields[2] && fields[3] && fields[4] && !fields[5])
        && (index == 6 ==> fields[0] && fields[1] && fields[2] && fields[3] && fields[4] && fields[5] && !fields[6])
        && (index > 6 ==> fields[0] && fields[1] && fields[2] && fields[3] && fields[4] && fields[5] && fields[6]);
    assert(exact); // checks hosted_runtime_identity_rule with hosted_identity_policy_client::check_hosted_runtime_mismatch in hosted_identity::hosted_runtime_identity_preserves_every_category

    proof {
        reveal_strlit("one");
        reveal_strlit("two");
    }
    let changed = hosted_runtime_mismatch(
        HostedRuntimeIdentity { handle: "one", sandbox: "a", generation: 5, image: "i", spec: "s", contract: "c" },
        HostedRuntimeIdentity { handle: "two", sandbox: "a", generation: 3, image: "x", spec: "s", contract: "c" },
        lifecycle,
    );
    assert(changed == Some(HostedRuntimeMismatch::Handle));
}

pub fn check_hosted_identity_label(mismatch: HostedRuntimeMismatch) {
    let ghost text = match mismatch {
        HostedRuntimeMismatch::Handle => seq!['h', 'a', 'n', 'd', 'l', 'e'],
        HostedRuntimeMismatch::Sandbox => seq!['s', 'a', 'n', 'd', 'b', 'o', 'x'],
        HostedRuntimeMismatch::Generation => seq!['g', 'e', 'n', 'e', 'r', 'a', 't', 'i', 'o', 'n'],
        HostedRuntimeMismatch::Image => seq!['i', 'm', 'a', 'g', 'e'],
        HostedRuntimeMismatch::Spec => seq!['s', 'p', 'e', 'c'],
        HostedRuntimeMismatch::Contract => seq!['c', 'o', 'n', 't', 'r', 'a', 'c', 't'],
        HostedRuntimeMismatch::Lifecycle => seq!['l', 'i', 'f', 'e', 'c', 'y', 'c', 'l', 'e'],
    };
    proof {
        reveal_strlit("handle");
        reveal_strlit("sandbox");
        reveal_strlit("generation");
        reveal_strlit("image");
        reveal_strlit("spec");
        reveal_strlit("contract");
        reveal_strlit("lifecycle");
    }
    let result = hosted_identity_label(mismatch);
    assert(result@ == text); // checks hosted_identity_label_rule with hosted_identity_policy_client::check_hosted_identity_label in hosted_identity::hosted_runtime_identity_preserves_every_category
    let handle = hosted_identity_label(HostedRuntimeMismatch::Handle);
    let lifecycle = hosted_identity_label(HostedRuntimeMismatch::Lifecycle);
    assert(handle@ == "handle"@ && lifecycle@ == "lifecycle"@);
}

}
