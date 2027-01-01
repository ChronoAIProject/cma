use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn configured_scheme_rule(scheme: &str, secure: Option<bool>) -> bool {
    secure == if scheme@ == "http"@ { Some(false) }
        else if scheme@ == "https"@ { Some(true) }
        else { None }
}

pub open spec fn endpoint_authority_rule(
    has_host: bool, username: &str, password: bool, query: bool, fragment: bool, cannot_be_base: bool, allowed: bool,
) -> bool {
    allowed <==> has_host && username@.len() == 0 && !password && !query && !fragment && !cannot_be_base
}

pub open spec fn native_request_kind_rule(route: Option<ProviderMutationRoute<'_>>, kind: NativeRequest) -> bool {
    match route {
        Some(ProviderMutationRoute::Stop) | Some(ProviderMutationRoute::PurgeSlot(_)) => kind == NativeRequest::StopOrPurge,
        _ => kind == NativeRequest::Mutation,
    }
}

pub open spec fn workspace_removal_audit_rule(route: ProviderMutationRoute<'_>) -> bool {
    route is RemoveWorkspace
}

pub open spec fn provider_mutation_path_rule(route: ProviderMutationRoute<'_>, result: (&str, Option<&str>)) -> bool {
    match route {
        ProviderMutationRoute::Bootstrap => result.0@ == "/runtime/bootstrap"@ && result.1 is None,
        ProviderMutationRoute::BootstrapPrepared => result.0@ == "/runtime/bootstrap/prepared"@ && result.1 is None,
        ProviderMutationRoute::InitializeWorkspace => result.0@ == "/runtime/workspaces/initialize"@ && result.1 is None,
        ProviderMutationRoute::RemoveWorkspace => result.0@ == "/runtime/workspaces/remove"@ && result.1 is None,
        ProviderMutationRoute::OpenComplete => result.0@ == "/runtime/agents/open-complete"@ && result.1 is None,
        ProviderMutationRoute::PurgeSlot(slot) => result.0@ == "/runtime/agents/{slot}/purge"@ && result.1 is Some && result.1->Some_0@ == slot@,
        ProviderMutationRoute::RestoreAndReopen => result.0@ == "/runtime/restore-reopen-batch"@ && result.1 is None,
        _ => result.0@ == "/runtime/control"@ && result.1 is None,
    }
}

pub open spec fn ascii_http_byte(original: u8, prefix: u8) -> bool {
    if 65 <= original <= 90 { original as int + 32 == prefix as int } else { original == prefix }
}

pub open spec fn ascii_http_prefix_rule(bytes: Seq<u8>, prefix: Seq<u8>, equal: bool) -> bool {
    equal <==> prefix.len() <= bytes.len()
        && forall |i: int| 0 <= i < prefix.len() ==> ascii_http_byte(#[trigger] bytes[i], prefix[i])
}

pub open spec fn advertised_proxy_rule(explicit: Option<&str>, bytes: Seq<u8>, route: AdvertisedProxy) -> bool {
    match explicit {
        Some(scheme) => {
            let scheme = scheme.spec_bytes();
            if (scheme.len() == 4 && ascii_http_prefix_rule(scheme, b"http"@, true))
                || (scheme.len() == 5 && ascii_http_prefix_rule(scheme, b"https"@, true)) {
                route == AdvertisedProxy::Explicit
            } else {
                route == AdvertisedProxy::Refused
            }
        },
        None => if ascii_http_prefix_rule(bytes, b"http:"@, true)
            || ascii_http_prefix_rule(bytes, b"https:"@, true) {
            route == AdvertisedProxy::Refused
        } else {
            route == AdvertisedProxy::Relative
        },
    }
}

pub open spec fn endpoint_receiver_rule<T, Direct>(native: Option<T>, direct: Direct, selected: Result<T, Direct>) -> bool {
    selected == match native { Some(value) => Ok(value), None => Err(direct) }
}

pub open spec fn endpoint_native_flags_rule(kind: NativeRequest, result: (bool, bool)) -> bool {
    match kind {
        NativeRequest::Control => result == (false, false),
        NativeRequest::Mutation => result == (true, false),
        NativeRequest::StopOrPurge => result == (true, true),
    }
}

pub open spec fn endpoint_scheme_rule(secure: bool, websocket: bool, scheme: &str) -> bool {
    scheme@ == if websocket { if secure { "wss"@ } else { "ws"@ } }
        else { if secure { "https"@ } else { "http"@ } }
}

}
