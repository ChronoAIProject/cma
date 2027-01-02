use super::{service_member, service_order_prefix, service_roster_distinct};
use crate::sandbox_service_validation::{sandbox_service_grant_result, service_grant_authorized};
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

#[verifier::opaque]
pub open spec fn grant_stamp_seconds(stamp: &str) -> int {
    let bytes = stamp.spec_bytes();
    let (y, m, d) = (bytes.subrange(0, 4), bytes.subrange(5, 7), bytes.subrange(8, 10));
    day_index(positional(y), positional(m), positional(d)) * 86_400
        + positional(bytes.subrange(11, 13)) * 3_600
        + positional(bytes.subrange(14, 16)) * 60
        + positional(bytes.subrange(17, 19))
}

#[verifier::opaque]
pub open spec fn grant_stamp_valid(stamp: &str) -> bool {
    !utc_text_result(stamp, None)
}

proof fn grant_stamp_observed(stamp: &str, observed: Option<u64>)
    requires utc_text_result(stamp, observed),
    ensures
        (observed is Some <==> grant_stamp_valid(stamp)),
        observed is Some ==> observed->0 as int == grant_stamp_seconds(stamp),
{
    reveal(grant_stamp_seconds);
    reveal(grant_stamp_valid);
}

pub open spec fn grant_header_valid(grant: &ServiceGrant<'_>) -> bool {
    &&& grant_stamp_valid(grant.authorized_at)
    &&& service_grant_authorized(grant, grant_stamp_seconds(grant.authorized_at) as u64)
}

proof fn grant_header_observed(grant: &ServiceGrant<'_>, observed: Result<u64, ()>)
    requires sandbox_service_grant_result(grant, observed)
    ensures
        (observed is Ok <==> grant_header_valid(grant)),
        observed is Ok ==> observed->Ok_0 as int == grant_stamp_seconds(grant.authorized_at),
{
    match observed {
        Ok(at) => grant_stamp_observed(grant.authorized_at, Some(at)),
        Err(()) => {
            if utc_text_result(grant.authorized_at, None) {
                grant_stamp_observed(grant.authorized_at, None);
            } else {
                let at = choose |at: u64| #[trigger] utc_text_result(grant.authorized_at, Some(at))
                    && !service_grant_authorized(grant, at);
                grant_stamp_observed(grant.authorized_at, Some(at));
            }
        },
    }
}

pub open spec fn grant_previous_at(grants: &[StoredServiceGrant<'_>], created: u64, at: int) -> u64 {
    if at == 0 { created }
    else { grant_stamp_seconds(grants@[at - 1].authorized_at) as u64 }
}

pub open spec fn grant_previous_floor(grants: &[StoredServiceGrant<'_>], at: int) -> u64 {
    if at == 0 { 0 } else { grants@[at - 1].floor }
}

#[verifier::opaque]
pub open spec fn grant_history_row(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>], created: u64, updated: u64, at: int) -> bool {
    let grant = grants@[at];
    let header = ServiceGrant {
        owner: parent.owner,
        author: grant.author,
        authorized_at: grant.authorized_at,
        previous_at: grant_previous_at(grants, created, at),
        updated_at: updated,
        count: grant.services@.len() as usize,
        floor: grant.floor,
        previous_floor: grant_previous_floor(grants, at),
        reserved: parent.reserved,
    };
    &&& grant_header_valid(&header)
    &&& service_order_prefix(grant.services, grant.services@.len() as int)
    &&& fresh_grant_prefix(parent.reaches, grants@.take(at), grant.services, grant.services@.len() as int)
    &&& grant_service_total(grants@, (at + 1) as nat) <= 32
}

proof fn grant_history_row_components(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>], created: u64, updated: u64, at: int, header: &ServiceGrant<'_>)
    requires
        0 <= at < grants@.len(),
        header.owner == parent.owner,
        header.author == grants@[at].author,
        header.authorized_at == grants@[at].authorized_at,
        header.previous_at == grant_previous_at(grants, created, at),
        header.updated_at == updated,
        header.count == grants@[at].services@.len(),
        header.floor == grants@[at].floor,
        header.previous_floor == grant_previous_floor(grants, at),
        header.reserved == parent.reserved,
    ensures
        grant_history_row(parent, grants, created, updated, at) <==>
            grant_header_valid(header)
            && service_order_prefix(grants@[at].services, grants@[at].services@.len() as int)
            && fresh_grant_prefix(parent.reaches, grants@.take(at), grants@[at].services, grants@[at].services@.len() as int)
            && grant_service_total(grants@, (at + 1) as nat) <= 32,
{
    reveal(grant_history_row);
}

proof fn grant_count_next(grants: Seq<StoredServiceGrant<'_>>, at: nat)
    requires at < grants.len(),
    ensures grant_service_total(grants, at + 1) == grant_service_total(grants, at) + grants[at as int].services@.len(),
{
    reveal_with_fuel(grant_service_total, 2);
}

pub open spec fn grant_history_prefix(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>], created: u64, updated: u64, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> #[trigger] grant_history_row(parent, grants, created, updated, i)
}

pub open spec fn legacy_grant_history_accepted(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>]) -> bool {
    let created = grant_stamp_seconds(parent.created) as u64;
    let updated = grant_stamp_seconds(parent.updated) as u64;
    grants@.len() == 0 || (grant_stamp_valid(parent.created)
        && grant_stamp_valid(parent.updated)
        && grant_history_prefix(parent, grants, created, updated, grants@.len() as int))
}

pub open spec fn legacy_service_grants_result(parent: LegacyServiceParent<'_>, grants: &[StoredServiceGrant<'_>], result: Result<(), SandboxModelError>) -> bool {
    let accepted = legacy_grant_history_accepted(parent, grants);
    &&& (result is Ok <==> accepted)
    &&& (result is Err ==> result->Err_0 == SandboxModelError::InvalidValue { field: "sandbox.service_access" })
}

}
