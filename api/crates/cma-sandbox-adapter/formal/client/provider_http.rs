use cma_sandbox_adapter::{provider_client_policy::*, provider_response_policy::*};
use vstd::prelude::*;

verus! {

pub fn checks_declared_length(length: Option<u64>) {
    let accepted = provider_declared_length_allowed(length);
    let exact = provider_declared_length_allowed(Some(4_194_304));
    let extra = provider_declared_length_allowed(Some(4_194_305));
    assert(exact && !extra && accepted == !(length is Some && length->Some_0 > 4_194_304)); // checks provider_declared_length_rule with provider_http::checks_declared_length in provider_http::provider_get_refuses_bad_status_and_oversize
}

pub fn checks_chunk(held: usize, additional: usize) {
    let fits = provider_body_chunk_allowed(held, additional);
    let exact = provider_body_chunk_allowed(4_194_303, 1);
    let extra = provider_body_chunk_allowed(4_194_304, 1);
    let overflow = provider_body_chunk_allowed(usize::MAX, 1);
    assert(exact && !extra && !overflow && fits == ((held as int) + (additional as int) < 4_194_305)); // checks provider_body_chunk_rule with provider_http::checks_chunk in provider_http::provider_stream_body_keeps_the_exact_size_limit
}

pub fn checks_status(code: u16) {
    let success = provider_http_success(code);
    let first = provider_http_success(200);
    let last = provider_http_success(299);
    let redirect = provider_http_success(300);
    assert(first && last && !redirect && success == (199 < code && code < 300)); // checks provider_http_status_rule with provider_http::checks_status in provider_http::provider_get_refuses_bad_status_and_oversize
}

pub fn checks_delete_status(code: u16) {
    let complete = provider_http_delete_complete(code);
    let last = provider_http_delete_complete(299);
    let absent = provider_http_delete_complete(404);
    let forbidden = provider_http_delete_complete(403);
    assert(last && absent && !forbidden && complete == ((199 < code && code < 300) || code == 404)); // checks provider_http_delete_rule with provider_http::checks_delete_status in provider_http::provider_delete_uses_http_status_without_reading_success_bodies
}

pub fn checks_page_action() {
    let next = provider_page_action(49, 50, Some((true, 17)));
    let last = provider_page_action(50, 50, Some((false, 17)));
    let unpaged = provider_page_action(50, 50, None);
    let incomplete = provider_page_action(50, 50, Some((true, 17)));
    assert(next is Continue && last is Complete && unpaged is Complete // checks provider_page_action_rule with provider_http::checks_page_action in provider_http::provider_listing_refuses_an_advertised_page_beyond_the_limit
        && incomplete == ProviderPageAction::Incomplete { pages: 50, page_size: 17 });
}

pub fn checks_detail(body: &str) {
    let (prefix, suffix) = provider_detail_prefix(body);
    proof {
        reveal_strlit("...");
        reveal_strlit("");
        assert(body@.take(body@.len() as int) =~= body@);
    }
    assert(prefix@.len() <= 300 && (forall|i: int| 0 <= i < prefix@.len() ==> #[trigger] prefix@[i] == body@[i]) // checks provider_detail_prefix_rule with provider_http::checks_detail in provider_http::provider_rejection_preserves_the_first_300_unicode_scalars
        && if body@.len() <= 300 { prefix@ == body@ && suffix@ == ""@ }
           else { prefix@.len() == 300 && suffix@ == "..."@ });
}

pub fn checks_preflight() {
    let both = cleanup_preflight(Some(23u64), Some(9u32));
    let no_authority = cleanup_preflight(None::<u64>, Some(9u32));
    let no_reclaimer = cleanup_preflight(Some(23u64), None::<u32>);
    assert(both == Some((23, 9)) && no_authority is None && no_reclaimer is None); // checks cleanup_preflight_rule with provider_http::checks_preflight in provider_http::cleanup_routes_keep_the_original_values
}

pub fn checks_authority() {
    let pending = cleanup_authority_allows(Some(false));
    let ready = cleanup_authority_allows(Some(true));
    let legacy = cleanup_authority_allows(None);
    assert(!pending && ready && legacy); // checks cleanup_authority_rule with provider_http::checks_authority in provider_http::cleanup_routes_keep_the_original_values
}

pub fn checks_capture_route() {
    let fenced = cleanup_delete_route(Some(17u64), 23u32);
    let unfenced = cleanup_delete_route(None::<u64>, 23u32);
    assert(fenced == CleanupDeleteRoute::Fenced(17, 23) && unfenced == CleanupDeleteRoute::Unfenced(23)); // checks cleanup_delete_route_rule with provider_http::checks_capture_route in provider_http::cleanup_routes_keep_the_original_values
}

}
