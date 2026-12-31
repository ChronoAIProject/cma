use cma_sandbox_domain::sandbox::service_access::{
    additive_service_name_valid, cold_service_access_settled, scope_service_ids_valid,
    scope_service_name_valid, service_access_request_time_valid, service_access_rotation_required,
    stored_service_grant_header_valid, StoredServiceGrantHeader,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::{access_service_byte, access_service_name, access_service_utf8};
use cma_types::ServiceId;
use vstd::prelude::*;

verus! {

pub fn check_service_access_settlement(
    status: SandboxStatus, runtime: bool, capture: bool, pending: bool,
) {
    let idle = cold_service_access_settled(SandboxStatus::Paused, false, false, false);
    let ready = cold_service_access_settled(SandboxStatus::Active, false, false, false);
    let issuance = cold_service_access_settled(SandboxStatus::Paused, false, false, true);
    assert(idle && !ready && !issuance); // checks service_access_settled_rule with service_access_rules_client::check_service_access_settlement in service_access_rules::service_access_boundaries
    let result = cold_service_access_settled(status, runtime, capture, pending);
    assert(result <==> status is Paused && !runtime && !capture && !pending);
}

pub fn check_service_access_rotation(floor: u64, current: Option<u64>) {
    let same = service_access_rotation_required(7, Some(7));
    let newer = service_access_rotation_required(7, Some(8));
    assert(same && !newer); // checks service_access_rotation_rule with service_access_rules_client::check_service_access_rotation in service_access_rules::service_access_boundaries
    let missing = service_access_rotation_required(7, None);
    let zero = service_access_rotation_required(0, None);
    assert(missing && !zero);
    let result = service_access_rotation_required(floor, current);
    match current {
        Some(generation) => assert(result <==> floor > 0 && generation <= floor),
        None => assert(result <==> floor > 0),
    }
}

pub fn check_additive_service_name(name: &str, empty_name: &str, at_limit: &str, over_limit: &str)
    requires
        empty_name@.len() == 0,
        at_limit@ == Seq::new(256, |index: int| 'x'),
        over_limit@ == Seq::new(257, |index: int| 'x'),
        vstd::utf8::encode_utf8(at_limit@).len() == 256,
        vstd::utf8::encode_utf8(over_limit@).len() == 257,
{
    let allowed = additive_service_name_valid(at_limit);
    let too_long = additive_service_name_valid(over_limit);
    assert(allowed && !too_long); // checks additive_service_name_rule with service_access_rules_client::check_additive_service_name in service_access_rules::service_access_boundaries
    let empty = additive_service_name_valid(empty_name);
    assert(!empty);
    let result = additive_service_name_valid(name);
    assert(result ==> name@.len() > 0 && vstd::utf8::encode_utf8(name@).len() <= 256);
    assert(result ==> !name@[0].is_whitespace() && !name@.last().is_whitespace());
}

pub fn check_scope_service_name(allowed: &str, empty: &str, separator: &str)
    requires
        vstd::utf8::encode_utf8(allowed@) == seq![b'A'],
        vstd::utf8::encode_utf8(empty@).len() == 0,
        vstd::utf8::encode_utf8(separator@) == seq![b'/'],
{
    let normal = scope_service_name_valid(allowed);
    let blank = scope_service_name_valid(empty);
    assert(normal && !blank); // checks scope_service_name_rule with service_access_rules_client::check_scope_service_name in service_access_rules::live_scope_service_boundaries
    let misplaced = scope_service_name_valid(separator);
    assert(!misplaced) by {
        if misplaced {
            assert(access_service_byte(vstd::utf8::encode_utf8(separator@)[0]));
        }
    };
}

pub fn check_scope_service_ids(allowed: &[ServiceId], separator: &[ServiceId])
    requires
        allowed.len() == 1,
        separator.len() == 1,
        vstd::utf8::encode_utf8(allowed@[0].0@) == seq![b'A'],
        vstd::utf8::encode_utf8(separator@[0].0@) == seq![b'/'],
{
    let nonempty = scope_service_ids_valid(allowed);
    let empty = scope_service_ids_valid(&[]);
    assert(nonempty && !empty); // checks scope_service_ids_rule with service_access_rules_client::check_scope_service_ids in service_access_rules::live_scope_service_boundaries
    let misplaced = scope_service_ids_valid(separator);
    assert(!misplaced) by {
        if misplaced {
            assert(access_service_name(access_service_utf8(separator@[0].0)));
            assert(access_service_byte(vstd::utf8::encode_utf8(separator@[0].0@)[0]));
        }
    };
}

pub fn check_stored_grant_header(owner: &str, foreign: &str, header: StoredServiceGrantHeader<'_>)
    requires owner@ != foreign@,
{
    let reference = StoredServiceGrantHeader {
        owner, author: owner, previous_time: 3, issued_time: 4, updated_time: 4,
        previous_floor: 6, floor: 7, reserved: 7,
    };
    let exact = stored_service_grant_header_valid(reference);
    let reused = stored_service_grant_header_valid(StoredServiceGrantHeader { floor: 6, ..reference });
    assert(exact && !reused); // checks stored_grant_header_rule with service_access_rules_client::check_stored_grant_header in service_access_rules::grant_owner_time_and_generation
    let wrong_owner = stored_service_grant_header_valid(StoredServiceGrantHeader { author: foreign, ..reference });
    assert(!wrong_owner);
    let result = stored_service_grant_header_valid(header);
    assert(result ==> header.author@ == header.owner@ && header.previous_time <= header.issued_time
        && header.issued_time <= header.updated_time && header.previous_floor < header.floor
        && header.floor <= header.reserved);
}

pub fn check_service_access_request_time(issued: Option<u64>, prior: Option<u64>) {
    let equal = service_access_request_time_valid(Some(7), Some(7));
    let earlier = service_access_request_time_valid(Some(6), Some(7));
    assert(equal && !earlier); // checks service_access_request_time_rule with service_access_rules_client::check_service_access_request_time in service_access_rules::grant_owner_time_and_generation
    let missing_issued = service_access_request_time_valid(None, Some(7));
    let missing_prior = service_access_request_time_valid(Some(7), None);
    assert(!missing_issued && !missing_prior);
    let result = service_access_request_time_valid(issued, prior);
    match (issued, prior) {
        (Some(now), Some(previous)) => assert(result <==> now >= previous),
        _ => assert(!result),
    }
}

}
