use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn cleanup_member_owner_rule(
    observed: ObservedCleanupMember<'_>,
    namespace: &str,
    claim_name: &str,
    claim_uid: &str,
    result: bool,
) -> bool {
    let exact_resource = match observed.resource {
        Some((version, kind)) => version@ == "agents.x-k8s.io/v1beta1"@ && kind@ == "Sandbox"@,
        None => false,
    };
    let exact_owner = observed.owners@.len() == 1 && {
        let owner = observed.owners@[0];
        owner.api_version@ == NATIVE_POOL_API_VERSION@
            && owner.kind@ == "SandboxClaim"@
            && owner.uid@ == claim_uid@
            && owner.name@ == claim_name@
            && owner.controller == Some(true)
    };
    result == (observed.namespace.is_some() && observed.namespace->Some_0@ == namespace@
        && exact_resource && exact_owner
        && dns_label_rule(observed.name.spec_bytes())
        && observed.uid.is_some() && dns_label_rule(observed.uid->Some_0.spec_bytes())
        && observed.resource_version.is_some() && observed.resource_version->Some_0@.len() > 0)
}

pub open spec fn cleanup_member_action_rule<T>(
    observed_uid: Option<&str>,
    retained_uid: &str,
    deletion_timestamp: Option<&T>,
    result: CleanupMemberAction,
) -> bool {
    let original = observed_uid.is_some() && observed_uid->Some_0@ == retained_uid@;
    let terminating = deletion_timestamp.is_some();
    match result {
        CleanupMemberAction::Replaced => !original,
        CleanupMemberAction::AlreadyTerminating => original && terminating,
        CleanupMemberAction::Delete => original && !terminating,
    }
}

}
