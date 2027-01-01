use cma_sandbox_adapter::hosted_provider_endpoint_policy::*;
use vstd::prelude::*;

verus! {

pub fn configured_scheme() {
    let plain = configured_http_secure("http");
    let secure = configured_http_secure("https");
    let refused = configured_http_secure("ftp");
    assert(plain == Some(false) && secure == Some(true) && refused is None); // checks configured_scheme_rule with provider_endpoint_policy::configured_scheme in provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
}

pub fn authority() {
    let clean = endpoint_authority_allowed(true, "", false, false, false, false);
    let password = endpoint_authority_allowed(true, "", true, false, false, false);
    let query = endpoint_authority_allowed(true, "", false, true, false, false);
    assert(clean && !password && !query); // checks endpoint_authority_rule with provider_endpoint_policy::authority in provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
}

pub fn mutation_lane() {
    let stop = native_request_kind(Some(ProviderMutationRoute::Stop));
    let purge = native_request_kind(Some(ProviderMutationRoute::PurgeSlot("agent")));
    let other = native_request_kind(Some(ProviderMutationRoute::OpenComplete));
    let no_mutation = native_request_kind(None);
    assert(stop == NativeRequest::StopOrPurge && purge == NativeRequest::StopOrPurge && other == NativeRequest::Mutation && no_mutation == NativeRequest::Mutation); // checks native_request_kind_rule with provider_endpoint_policy::mutation_lane in provider_endpoint::mutation_path_keeps_lane_and_exact_slot
}

pub fn mutation_paths() {
    let (path, slot) = mutation_path(ProviderMutationRoute::PurgeSlot("agent"));
    let (stop, no_slot) = mutation_path(ProviderMutationRoute::Stop);
    assert(path@ == "/runtime/agents/{slot}/purge"@ && slot is Some && slot->Some_0@ == "agent"@ && stop@ == "/runtime/control"@ && no_slot is None); // checks provider_mutation_path_rule with provider_endpoint_policy::mutation_paths in provider_endpoint::mutation_path_keeps_lane_and_exact_slot
}

pub fn advertised_scheme() {
    let explicit = advertised_proxy(Some("HTtPs"), b"HTtPs://runtime.example");
    let incomplete = advertised_proxy(None, b"hTtP:runtime.example");
    let host = advertised_proxy(None, b"runtime.example");
    assert(explicit == AdvertisedProxy::Explicit && incomplete == AdvertisedProxy::Refused && host == AdvertisedProxy::Relative); // checks advertised_proxy_rule with provider_endpoint_policy::advertised_scheme in provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
}

pub fn receiver_precedence() {
    let native = endpoint_receiver(Some(7u64), Some(3u64));
    let fallback = endpoint_receiver(None::<u64>, Some(3u64));
    assert(native == Ok(7) && fallback == Err(Some(3))); // checks endpoint_receiver_rule with provider_endpoint_policy::receiver_precedence in provider_endpoint::native_receiver_prefers_converted_binding_and_preserves_direct_fallback
}

pub fn native_flags() {
    let control = endpoint_native_flags(NativeRequest::Control);
    let mutation = endpoint_native_flags(NativeRequest::Mutation);
    let stop = endpoint_native_flags(NativeRequest::StopOrPurge);
    assert(control == (false, false) && mutation == (true, false) && stop == (true, true)); // checks endpoint_native_flags_rule with provider_endpoint_policy::native_flags in provider_endpoint::mutation_path_keeps_lane_and_exact_slot
}

pub fn derived_schemes() {
    let plain = endpoint_scheme(false, false);
    let secure = endpoint_scheme(true, false);
    let websocket = endpoint_scheme(false, true);
    let secure_websocket = endpoint_scheme(true, true);
    assert(plain@ == "http"@ && secure@ == "https"@ && websocket@ == "ws"@ && secure_websocket@ == "wss"@); // checks endpoint_scheme_rule with provider_endpoint_policy::derived_schemes in provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
}

pub fn exact_prefix() {
    let good = ascii_http_prefix(b"HTTP:x", b"http:");
    let short = ascii_http_prefix(b"HTT", b"http:");
    let different = ascii_http_prefix(b"HTTX:x", b"http:");
    assert(good && !short && !different); // checks ascii_http_prefix_rule with provider_endpoint_policy::exact_prefix in provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
}

}
