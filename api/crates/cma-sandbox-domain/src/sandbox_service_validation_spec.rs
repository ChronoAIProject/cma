use cma_types::clock::{checked::{day_index, positional}, utc_text_result};
use cma_types::content_digest::order::lex_less;
use cma_types::{has_control, no_edge_whitespace};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn service_grant_authorized(grant: &ServiceGrant<'_>, at: u64) -> bool {
    grant.owner@ == grant.author@ && grant.previous_at <= at <= grant.updated_at
        && grant.count > 0 && grant.previous_floor < grant.floor <= grant.reserved
}

pub open spec fn sandbox_service_grant_result(grant: &ServiceGrant<'_>, result: Result<u64, ()>) -> bool {
    match result {
        Ok(at) => utc_text_result(grant.authorized_at, Some(at)) && service_grant_authorized(grant, at),
        Err(()) => utc_text_result(grant.authorized_at, None) ||
            (exists |at: u64| #[trigger] utc_text_result(grant.authorized_at, Some(at)) && !service_grant_authorized(grant, at)),
    }
}

pub open spec fn sandbox_additional_service_result(value: &str, valid: bool) -> bool {
    valid <==> 1 <= value.spec_bytes().len() <= 256 && no_edge_whitespace(value@) && !has_control(value@)
}

pub open spec fn sandbox_runtime_service_result(value: &str, valid: bool) -> bool {
    valid <==> 1 <= value.spec_bytes().len() <= 512 && !has_control(value@)
}

pub open spec fn sandbox_service_pair_result(left: &str, right: &str, valid: bool) -> bool {
    valid <==> lex_less(left.spec_bytes(), right.spec_bytes())
}

pub open spec fn sandbox_service_count_result(prior: usize, additional: usize, result: Option<usize>) -> bool {
    let total = prior as int + additional as int;
    &&& ((result matches Some(value) && value == total) <==> total <= 32)
    &&& (result is None <==> total > 32)
}

pub open spec fn sandbox_service_scope_identity_result(managed: bool, revision: u64, owner: &str, author: &str, valid: bool) -> bool {
    valid <==> managed && revision > 0 && owner@ == author@
}

pub open spec fn sandbox_service_scope_stamps_result(bound: &str, authorized: &str, created: &str, updated: &str, valid: bool) -> bool {
    let interpreted = |text: &str| {
        let bytes = text.spec_bytes();
        let (y, m, d) = (bytes.subrange(0, 4), bytes.subrange(5, 7), bytes.subrange(8, 10));
        day_index(positional(y), positional(m), positional(d)) * 86_400
            + positional(bytes.subrange(11, 13)) * 3_600
            + positional(bytes.subrange(14, 16)) * 60
            + positional(bytes.subrange(17, 19))
    };
    valid <==> !utc_text_result(bound, None) && !utc_text_result(authorized, None)
        && !utc_text_result(created, None) && !utc_text_result(updated, None)
        && interpreted(bound) <= interpreted(authorized)
        && interpreted(created) <= interpreted(authorized) <= interpreted(updated)
}

pub open spec fn sandbox_service_scope_floor_result(floor: u64, reserved: u64, prior: Option<u64>, valid: bool) -> bool {
    valid <==> 1 <= floor <= reserved && (prior is None || (prior matches Some(value) && value < floor))
}

}
