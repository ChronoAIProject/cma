use cma_auth::access_retirement::*;
use cma_auth::person_access::StoredAccess;
use vstd::prelude::*;

verus! {

pub fn check_recovery(scope: Scope<'_>, id: &str, retiring: bool, owns_work: bool, managed: bool, displaced: bool) {
    let recovery = Recovery { retiring, owns_work, managed };
    let allowed = retiring && managed && owns_work;
    let valid = cma_auth::rules::valid_provider_key_id(id);
    let locate = retirement(Observation::Locate { id, current: false, pending: false, debt: false, recovery });
    let sealed = retirement(Observation::Debt {
        owner: OwnerAttempt::Hold { reauthorization: true }, expected: scope, actual: scope,
        recovery, id, access: Some(StoredAccess::Absent), claim: true,
    });
    let direct = retirement(Observation::Managed {
        owner: OwnerAttempt::Managed { approval_needed: true }, expected: scope, issuance: Some(Some(scope)),
        recovery, displaced, named: true, claim: true, access: Some(StoredAccess::Absent),
    });
    assert((locate is InspectCustody) == (valid && allowed));
    assert((sealed is EndKey) == (valid && allowed));
    assert((direct is EndKey) == (allowed || (managed && displaced)));
}

pub fn check_retirement(scope: Scope<'_>, id: &str, claim: bool, ended: bool, status: Option<u16>) {
    let parent = Recovery { retiring: false, owns_work: false, managed: true };
    let live_parent = Recovery { retiring: true, owns_work: true, managed: true };
    let hold = retirement(Observation::Begin {
        owner: OwnerAttempt::Hold { reauthorization: true }, configured: true,
    });
    let retry = retirement(Observation::Begin {
        owner: OwnerAttempt::Retry { reauthorization: false }, configured: true,
    });
    let off = retirement(Observation::Begin {
        owner: OwnerAttempt::Managed { approval_needed: true }, configured: false,
    });
    assert(hold is CheckSeal && retry is Keep && off is Keep);
    let entry = Entry { reference: None, granted_at_ms: None, mint: None, issuance: None };
    let orphan = Entry { reference: Some((1, false)), granted_at_ms: None, mint: None, issuance: None };
    let rows = [entry, entry];
    let repeated = retirement(Observation::Seal {
        owner: scope.owner, sealed_owner: scope.owner, sandbox: scope.sandbox, sealed_sandbox: scope.sandbox,
        entries: &rows, distinct: 1, same_targets: true,
    });
    let intact = retirement(Observation::Seal {
        owner: scope.owner, sealed_owner: scope.owner, sandbox: scope.sandbox, sealed_sandbox: scope.sandbox,
        entries: &[entry], distinct: 1, same_targets: true,
    });
    let broken = retirement(Observation::Seal {
        owner: scope.owner, sealed_owner: scope.owner, sandbox: scope.sandbox, sealed_sandbox: scope.sandbox,
        entries: &[entry, orphan], distinct: 2, same_targets: true,
    });
    assert(repeated is Keep && intact is Covered && broken is Keep);
    let before = retirement(Observation::BeforeParent { claim });
    let missing = retirement(Observation::Parent { present: false });
    assert((before is ReadParent) == claim && missing is Keep);
    let invalid = retirement(Observation::Row { valid: false, owner: scope.owner, subject: scope.owner });
    let row = retirement(Observation::Row { valid: true, owner: scope.owner, subject: scope.owner });
    let held = retirement(Observation::Lease { remaining_nanos: Some(1) });
    let expired = retirement(Observation::Lease { remaining_nanos: Some(0) });
    assert(invalid == Action::Access(None) && row is CheckLease);
    assert(held == Action::Access(None) && expired is ReadStored);
    let lost = retirement(Observation::Debt {
        owner: OwnerAttempt::Hold { reauthorization: true },
        expected: scope, actual: scope, recovery: parent, id, access: None, claim: false,
    });
    let live = retirement(Observation::Debt {
        owner: OwnerAttempt::Hold { reauthorization: true },
        expected: scope, actual: scope, recovery: parent, id, access: Some(StoredAccess::Working), claim: true,
    });
    assert(lost is LostClaim && live is Retry);
    let pending = retirement(Observation::Locate { id, current: false, pending: true, debt: true, recovery: parent });
    assert(pending == (Action::Located { displaced: false, named: false }));
    let absent = retirement(Observation::Managed {
        owner: OwnerAttempt::Managed { approval_needed: true },
        expected: scope, issuance: None, recovery: parent, displaced: true,
        named: true, claim: true, access: Some(StoredAccess::Absent),
    });
    let unprepared = retirement(Observation::Managed {
        owner: OwnerAttempt::Managed { approval_needed: true },
        expected: scope, issuance: Some(None), recovery: parent, displaced: true,
        named: true, claim: true, access: Some(StoredAccess::Absent),
    });
    assert(absent is EndKey && unprepared is Keep);
    let no_approval = retirement(Observation::Managed {
        owner: OwnerAttempt::Managed { approval_needed: false },
        expected: scope, issuance: None, recovery: parent, displaced: true,
        named: true, claim: true, access: Some(StoredAccess::Absent),
    });
    let no_hold = retirement(Observation::Debt {
        owner: OwnerAttempt::Hold { reauthorization: false },
        expected: scope, actual: scope, recovery: live_parent, id, access: Some(StoredAccess::Absent), claim,
    });
    assert(no_approval is Keep);
    assert(claim ==> no_hold is Keep);
    assert(!claim ==> no_hold is LostClaim);
    let dot = retirement(Observation::Client { lengths: Some((4, 5)), id: ".." });
    let empty = retirement(Observation::Client { lengths: Some((4, 0)), id });
    let response = retirement(Observation::Response { status });
    assert(dot is Keep && empty is Keep && ((response is Ended) == (status == Some(200u16))));
    let after = retirement(Observation::AfterDelete { claim, ended });
    assert((after is Settle) == (claim && ended));
    assert(!claim ==> after is LostClaim); // checks retirement_rule with access_retirement_client::check_retirement in access_retirement::claim_loss_wins_before_and_after_delete
}

}
