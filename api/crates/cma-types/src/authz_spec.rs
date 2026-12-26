verus! {
// Caller::new binds the supplied identity to exactly the verified authority.
pub open spec fn bound(subject: SubjectId, auth: Authorization, caller: Caller) -> bool {
    caller.subject == subject && caller.authorization == auth
}

// Authorization::none promises the empty set.
pub open spec fn grants_nothing(grants: Set<Capability>) -> bool {
    grants == Set::<Capability>::empty()
}

// Membership is the only condition in the documented capability check.
pub open spec fn authorized(grants: Set<Capability>, requested: Capability, answer: bool) -> bool {
    answer == grants.contains(requested)
}

pub closed spec fn granted_set(a: &Authorization) -> Set<Capability> { a.0@ }
}

// Only proof clients outside this module need direct access to these rules.
pub use permissions::*;
