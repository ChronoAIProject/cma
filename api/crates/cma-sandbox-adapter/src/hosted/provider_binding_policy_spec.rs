use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn provider_binding_authority_rule(provenance: &str, fence: u64, result: bool) -> bool {
    result == (provider_finality_digest_rule(provenance.spec_bytes()) && fence > 0)
}

pub open spec fn provider_binding_rejoin_rule(
    retained: Option<(&str, &str)>, observed_boot: Option<&str>, conversation: &str, result: bool,
) -> bool {
    result == (retained is Some && observed_boot is Some
        && retained->Some_0.0@ == conversation@
        && retained->Some_0.1@ == observed_boot->Some_0@)
}

pub open spec fn provider_tool_descriptor_rule<Credential>(
    relay: Option<(&str, &Credential)>, local: &str, result: (&str, Option<&Credential>),
) -> bool {
    match relay {
        Some((endpoint, credential)) => result.0 == endpoint && result.1 == Some(credential),
        None => result.0 == local && result.1 is None,
    }
}

}
