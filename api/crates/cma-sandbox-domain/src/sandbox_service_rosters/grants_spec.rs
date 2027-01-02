use super::{service_member, service_order_prefix, service_roster_distinct};
use cma_types::clock::{checked::{day_index, positional}, utc_text_result};
use vstd::string::StringSliceAdditionalSpecFns;
use cma_types::{has_control, no_edge_whitespace};
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn earlier_grant_member(prior: &[StoredServiceGrant<'_>], service: Seq<char>) -> bool {
    prior_grant_member(prior@, service)
}

pub open spec fn prior_grant_member(prior: Seq<StoredServiceGrant<'_>>, service: Seq<char>) -> bool {
    exists |i: int| 0 <= i < prior.len() && #[trigger] service_member(prior[i].services, service)
}

pub open spec fn earlier_grant_membership_result(prior: &[StoredServiceGrant<'_>], service: &str, found: bool) -> bool {
    found <==> earlier_grant_member(prior, service@)
}

pub open spec fn new_grant_service(reaches: &[ServiceId], prior: &[StoredServiceGrant<'_>], service: Seq<char>) -> bool {
    fresh_grant_service(reaches, prior@, service)
}

pub open spec fn fresh_grant_service(reaches: &[ServiceId], prior: Seq<StoredServiceGrant<'_>>, service: Seq<char>) -> bool {
    1 <= encode_utf8(service).len() <= 256 && no_edge_whitespace(service) && !has_control(service)
        && !service_member(reaches, service) && !prior_grant_member(prior, service)
}

pub open spec fn new_grant_prefix(reaches: &[ServiceId], prior: &[StoredServiceGrant<'_>], services: &[ServiceId], end: int) -> bool {
    fresh_grant_prefix(reaches, prior@, services, end)
}

pub open spec fn fresh_grant_prefix(reaches: &[ServiceId], prior: Seq<StoredServiceGrant<'_>>, services: &[ServiceId], end: int) -> bool {
    forall |i: int| 0 <= i < end ==> fresh_grant_service(reaches, prior, (#[trigger] services@[i]).0@)
}

pub open spec fn legacy_grant_roster_result(reaches: &[ServiceId], prior: &[StoredServiceGrant<'_>], services: &[ServiceId], valid: bool) -> bool {
    &&& (valid <==> service_order_prefix(services, services@.len() as int)
        && new_grant_prefix(reaches, prior, services, services@.len() as int))
    &&& (valid ==> service_roster_distinct(services))
}

pub open spec fn grant_service_total(grants: Seq<StoredServiceGrant<'_>>, end: nat) -> nat
    decreases end,
{
    if end == 0 { 0nat }
    else { grant_service_total(grants, (end - 1) as nat) + grants[end - 1].services@.len() }
}

pub open spec fn grant_stamp_seconds(stamp: &str) -> int {
    let bytes = stamp.spec_bytes();
    let (y, m, d) = (bytes.subrange(0, 4), bytes.subrange(5, 7), bytes.subrange(8, 10));
    day_index(positional(y), positional(m), positional(d)) * 86_400
        + positional(bytes.subrange(11, 13)) * 3_600
        + positional(bytes.subrange(14, 16)) * 60
        + positional(bytes.subrange(17, 19))
}

pub open spec fn grant_previous_at(grants: &[StoredServiceGrant<'_>], created: u64, at: int) -> u64 {
    if at == 0 { created }
    else { grant_stamp_seconds(grants@[at - 1].authorized_at) as u64 }
}

pub open spec fn grant_previous_floor(grants: &[StoredServiceGrant<'_>], at: int) -> u64 {
    if at == 0 { 0 } else { grants@[at - 1].floor }
}

pub open spec fn grant_history_row(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>], created: u64, updated: u64, at: int) -> bool {
    let grant = grants@[at];
    let stamp = grant_stamp_seconds(grant.authorized_at);
    &&& !utc_text_result(grant.authorized_at, None)
    &&& grant.author@ == parent.owner@
    &&& grant_previous_at(grants, created, at) <= stamp <= updated
    &&& grant.services@.len() > 0
    &&& grant_previous_floor(grants, at) < grant.floor <= parent.reserved
    &&& service_order_prefix(grant.services, grant.services@.len() as int)
    &&& fresh_grant_prefix(parent.reaches, grants@.take(at), grant.services, grant.services@.len() as int)
    &&& grant_service_total(grants@, (at + 1) as nat) <= 32
}

pub open spec fn grant_history_prefix(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>], created: u64, updated: u64, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> #[trigger] grant_history_row(parent, grants, created, updated, i)
}

pub open spec fn legacy_grant_history_accepted(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>]) -> bool {
    let created = grant_stamp_seconds(parent.created) as u64;
    let updated = grant_stamp_seconds(parent.updated) as u64;
    grants@.len() == 0 || (!utc_text_result(parent.created, None)
        && !utc_text_result(parent.updated, None)
        && grant_history_prefix(parent, grants, created, updated, grants@.len() as int))
}

pub open spec fn legacy_service_grants_result(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>], result: Result<(), SandboxModelError>) -> bool {
    let accepted = legacy_grant_history_accepted(parent, grants);
    &&& (result is Ok <==> accepted)
    &&& (result is Err ==> result->Err_0 == SandboxModelError::InvalidValue { field: "sandbox.service_access" })
}

}
