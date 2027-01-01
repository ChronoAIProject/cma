//! Select the original proxy scheme, authority and mutation path.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_endpoint_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NativeRequest {
    Control,
    Mutation,
    StopOrPurge,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProviderMutationRoute<'a> {
    Bootstrap,
    BootstrapPrepared,
    InitializeWorkspace,
    RemoveWorkspace,
    OpenComplete,
    PurgeSlot(&'a str),
    RestoreAndReopen,
    PrepareResources,
    Restart,
    Stop,
    InstallSkill,
    RotateCredential,
}

#[cfg_attr(verus_keep_ghost, verus_spec(secure => ensures configured_scheme_rule(scheme, secure)))]
pub fn configured_http_secure(scheme: &str) -> Option<bool> {
    if scheme == "http" {
        Some(false)
    } else if scheme == "https" {
        Some(true)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures endpoint_authority_rule(has_host, username, password, query, fragment, cannot_be_base, allowed)))]
pub fn endpoint_authority_allowed(
    has_host: bool, username: &str, password: bool, query: bool, fragment: bool, cannot_be_base: bool,
) -> bool {
    has_host && username.is_empty() && !password && !query && !fragment && !cannot_be_base
}

#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures native_request_kind_rule(route, kind)))]
pub fn native_request_kind(route: Option<ProviderMutationRoute<'_>>) -> NativeRequest {
    match route {
        Some(ProviderMutationRoute::Stop | ProviderMutationRoute::PurgeSlot(_)) => NativeRequest::StopOrPurge,
        _ => NativeRequest::Mutation,
    }
}

// Rule — Only a Workspace removal dispatch has the identifier-only attempt audit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == workspace_removal_audit_rule(route)))]
pub fn workspace_removal_audit(route: ProviderMutationRoute<'_>) -> bool {
    matches!(route, ProviderMutationRoute::RemoveWorkspace)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_mutation_path_rule(route, result)))]
pub fn mutation_path<'a>(route: ProviderMutationRoute<'a>) -> (&'static str, Option<&'a str>) {
    use ProviderMutationRoute::*;
    match route {
        Bootstrap => ("/runtime/bootstrap", None),
        BootstrapPrepared => ("/runtime/bootstrap/prepared", None),
        InitializeWorkspace => ("/runtime/workspaces/initialize", None),
        RemoveWorkspace => ("/runtime/workspaces/remove", None),
        OpenComplete => ("/runtime/agents/open-complete", None),
        PurgeSlot(slot) => ("/runtime/agents/{slot}/purge", Some(slot)),
        RestoreAndReopen => ("/runtime/restore-reopen-batch", None),
        PrepareResources | Restart | Stop | InstallSkill | RotateCredential => ("/runtime/control", None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdvertisedProxy {
    Explicit,
    Relative,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures ascii_http_prefix_rule(bytes@, prefix@, equal)))]
pub fn ascii_http_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix@.len() <= bytes@.len(),
            forall |i: int| 0 <= i < index ==> ascii_http_byte(#[trigger] bytes@[i], prefix@[i]),
        decreases prefix@.len() - index,
    ))]
    while index < prefix.len() {
        let original = bytes[index];
        let lower = if b'A' <= original && original <= b'Z' { original + 32 } else { original };
        if lower != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures advertised_proxy_rule(explicit, bytes@, route)))]
pub fn advertised_proxy(explicit: Option<&str>, bytes: &[u8]) -> AdvertisedProxy {
    match explicit {
        Some(scheme) => {
            let scheme = scheme.as_bytes();
            if (scheme.len() == 4 && ascii_http_prefix(scheme, b"http"))
                || (scheme.len() == 5 && ascii_http_prefix(scheme, b"https"))
            {
                AdvertisedProxy::Explicit
            } else {
                AdvertisedProxy::Refused
            }
        }
        None if ascii_http_prefix(bytes, b"http:") || ascii_http_prefix(bytes, b"https:") => AdvertisedProxy::Refused,
        None => AdvertisedProxy::Relative,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures endpoint_receiver_rule(native, direct, selected)))]
pub fn endpoint_receiver<T, Direct>(native: Option<T>, direct: Direct) -> Result<T, Direct> {
    match native {
        Some(value) => Ok(value),
        None => Err(direct),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures endpoint_native_flags_rule(kind, result)))]
pub fn endpoint_native_flags(kind: NativeRequest) -> (bool, bool) {
    match kind {
        NativeRequest::Control => (false, false),
        NativeRequest::Mutation => (true, false),
        NativeRequest::StopOrPurge => (true, true),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(scheme => ensures endpoint_scheme_rule(secure, websocket, scheme)))]
pub fn endpoint_scheme(secure: bool, websocket: bool) -> &'static str {
    match (secure, websocket) {
        (true, true) => "wss",
        (false, true) => "ws",
        (true, false) => "https",
        (false, false) => "http",
    }
}
