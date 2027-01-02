use cma_sandbox_adapter::retained_native_identity::{
    append_claim_metadata, retained_cleanup_observation_equal, same_retained_cleanup,
    RetainedCleanup, RetainedCleanupObservation,
};
use cma_sandbox_contract::native_authority::ClaimField::{self, Absent, Number, Present, Text};
use cma_sandbox_contract::native_pool::NativePoolMember;
use vstd::prelude::*;

verus! {

pub fn check_retained_claim_metadata<'a>(
    name: &'a str,
    uid: &'a str,
    version: &'a str,
    sandbox: Option<&'a str>,
) {
    let mut fields = Vec::new();
    fields.push(Number(3));
    append_claim_metadata(&mut fields, name, uid, version, sandbox);
    let ghost expected = match sandbox {
        Some(value) => seq![Number(3), Text(name), Text(uid), Text(version), Present, Text(value)],
        None => seq![Number(3), Text(name), Text(uid), Text(version), Absent],
    };
    assert(fields@ =~= expected); // checks retained_claim_metadata with retained_native_identity_client::check_retained_claim_metadata in boundary::retained_native_identity::complete_claim_and_cleanup_coordinates
}

pub open spec fn member_coordinates(member: NativePoolMember) -> (Seq<char>, Seq<char>, Option<Seq<char>>) {
    (member.name@, member.uid@, match member.pvc_uid { None => None, Some(value) => Some(value@) })
}

pub open spec fn field_coordinates(left: &[ClaimField], right: &[ClaimField]) -> bool {
    left@.len() == right@.len()
        && forall|i: int| 0 <= i < left@.len() ==> match (#[trigger] left@[i], right@[i]) {
            (Text(a), Text(b)) => a@ == b@,
            (Text(_), _) => false,
            (_, Text(_)) => false,
            (a, b) => a == b,
        }
}

pub fn check_same_retained_cleanup(left: RetainedCleanup<'_>, right: RetainedCleanup<'_>) {
    let ghost a = left;
    let ghost b = right;
    let same = same_retained_cleanup(left, right);
    let ghost exact = field_coordinates(a.request, b.request)
        && match (a.recorded, b.recorded) {
            (None, None) => true,
            (Some(left), Some(right)) => field_coordinates(left, right),
            _ => false,
        }
        && a.members@.len() == b.members@.len()
        && forall|i: int| 0 <= i < a.members@.len() ==>
            member_coordinates(#[trigger] a.members@[i]) == member_coordinates(b.members@[i]);
    assert(same == exact); // checks retained_cleanup_identity with retained_native_identity_client::check_same_retained_cleanup in boundary::retained_native_identity::complete_claim_and_cleanup_coordinates
}

pub fn check_retained_cleanup_view(observation: &RetainedCleanupObservation<'_>) {
    let view = observation.as_view();
    assert(view.members@ == observation.members@); // checks retained_cleanup_view with retained_native_identity_client::check_retained_cleanup_view in boundary::retained_native_identity::complete_claim_and_cleanup_coordinates
    assert(view.request@ == observation.request@);
    assert((view.recorded is Some) == (observation.recorded is Some));
    assert(view.recorded is Some && observation.recorded is Some
        ==> view.recorded->0@ == observation.recorded->0@);
}

pub fn check_retained_cleanup_observation_equality(
    left: &RetainedCleanupObservation<'_>, right: &RetainedCleanupObservation<'_>,
) {
    let same = same_retained_cleanup(left.as_view(), right.as_view());
    assert(same == retained_cleanup_observation_equal(left, right));
}

}
