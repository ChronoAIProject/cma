use cma_auth::access_retirement::*;
use cma_auth::person_access::StoredAccess;
use cma_auth::retirement_custody::{custody, issuance_digest, issuance_mint_id, material_matches, MaterialKind, Custody, Inventory, Local, Material, Row};
use vstd::prelude::*;

verus! {

pub fn check_recovery(scope: Scope<'_>, id: &str, retiring: bool, owns_work: bool, managed: bool, displaced: bool) {
    let recovery = Recovery { retiring, owns_work, managed };
    let allowed = retiring && managed && owns_work;
    let valid = cma_auth::rules::valid_provider_key_id(id);
    let locate = retirement(Observation::Locate { id, local: Local { current: None, pending: None, debt: &[] }, recovery });
    let sealed = retirement(Observation::Debt {
        owner: OwnerAttempt::Hold { reauthorization: true }, expected: scope, actual: scope,
        recovery, id, access: Some(StoredAccess::Absent), claim: true,
    });
    let direct = retirement(Observation::Managed {
        owner: OwnerAttempt::Managed { approval_needed: true }, expected: scope, issuance: Some(Some(scope)),
        recovery, displaced, named: true, claim: true, access: Some(StoredAccess::Absent),
    });
    assert((locate is InspectCustody) == (valid && allowed));
    assert(!managed ==> sealed is Keep); // checks retirement_rule as retirement_managed with access_retirement_client::check_recovery in access_recovery::each_condition_is_required_even_with_a_live_claim definition of access_retirement::retirement
    assert(!owns_work ==> sealed is Keep); // checks retirement_rule as retirement_operation with access_retirement_client::check_recovery in access_recovery::each_condition_is_required_even_with_a_live_claim definition of access_retirement::retirement
    assert((sealed is EndKey) == (valid && allowed));
    assert((direct is EndKey) == (allowed || (managed && displaced)));
}

pub fn check_custody(id: &str, owner: &str, sandbox: &str, foreign: &str) {
    let empty = Local { current: None, pending: None, debt: &[] };
    let row = Row { owner, sandbox, id };
    let good = Material { row, same_source: true, matches_source: Some(true) };
    let other = Row { owner: foreign, sandbox, id };
    let bad = Material { row: other, same_source: true, matches_source: None };
    let invalid = Material { row, same_source: true, matches_source: Some(false) };
    let different = Material { row, same_source: false, matches_source: None };
    let initial = custody(id, empty, None);
    let loaded = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[], revocations: None }));
    assert(initial is ReadMaterials && loaded is ReadRevocations);
    let first = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[bad, good], revocations: None }));
    let early = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[good, bad], revocations: None }));
    let wrong = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[different], revocations: None }));
    let broken = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[invalid], revocations: None }));
    assert(owner@ != foreign@ ==> first is BadMaterial); // checks custody_rule as custody_scope with access_retirement_client::check_custody in access_recovery::only_the_next_in_scope_row_can_request_source_validation definition of retirement_custody::custody
    let pending = Material { row, same_source: true, matches_source: None };
    let checked = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[pending, bad], revocations: None }));
    assert(checked == Custody::CheckSource(0));
    let miss = Material { row: Row { owner, sandbox, id: foreign }, ..good };
    let next = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[miss, pending], revocations: None }));
    assert(foreign@ != id@ ==> next == Custody::CheckSource(1));
    assert(early is Named && wrong is BadMaterial && broken is BadMaterial);
    let debt = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[], revocations: Some(&[other, row]) }));
    assert(owner@ != foreign@ ==> debt is BadRevocation);
    let debts = [id];
    let local = custody(id, Local { current: None, pending: Some(id), debt: &debts }, None);
    assert(local is Named);
    let former = Local { current: None, pending: None, debt: &debts };
    assert(former.debt@[0]@ == id@);
    let displaced = custody(id, former, None);
    assert(displaced is Displaced);
    let absent = custody(id, empty, Some(Inventory { owner, sandbox, materials: &[], revocations: Some(&[]) }));
    assert(absent is Missing); // checks custody_rule with access_retirement_client::check_custody in access_recovery::the_first_decisive_custody_row_wins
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
    let pending = retirement(Observation::Locate { id, local: Local { current: None, pending: Some(id), debt: &[id] }, recovery: parent });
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

pub fn check_seal(bytes: &[u8], uuid: bool, i: usize) {
    let digest = issuance_digest(bytes);
    let ghost hex = bytes@.len() == 64 && forall |i: int| 0 <= i < bytes@.len() ==> {
        let b = #[trigger] bytes@[i];
        48 <= b <= 57 || 97 <= b <= 102
    };
    assert(digest == hex); // checks issuance_digest_rule with access_retirement_client::check_seal in access_recovery::issuance_seal_checks_every_byte_and_only_parses_the_suffix
    let parse = |suffix: &[u8]| -> (ok: bool)
        ensures ok == (uuid && i < suffix@.len() && suffix@[i as int] == 65)
    { uuid && i < suffix.len() && suffix[i] == b'A' };
    let mint = issuance_mint_id(bytes, parse);
    let ghost prefix = seq![109u8,105u8,110u8,116u8,95u8].is_prefix_of(bytes@);
    let ghost parsed = uuid && i + 5 < bytes@.len() && bytes@[i + 5] == 65;
    assert(mint == (if prefix { parsed } else { hex })); // checks issuance_mint_rule with access_retirement_client::check_seal in access_recovery::issuance_seal_checks_every_byte_and_only_parses_the_suffix
}

pub fn check_material(
    kind: MaterialKind, accepts: bool, route: bool, valid: Option<bool>, digest: Option<bool>,
) {
    let actual = material_matches(kind, accepts, route, valid, digest);
    let ghost managed = kind is Managed || kind is ManagedConnection;
    let ghost need_digest = accepts && !managed && !route && digest is None;
    let ghost approved = accepts && if managed {
        !route || (valid is Some && valid->0)
    } else {
        !route && digest is Some && digest->0
    };
    assert((actual is Accept) == approved);
    assert((actual is CheckRoute) == (accepts && managed && route && valid is None));
    assert((actual is CompareProviderId) == (need_digest && kind is Binding)); // checks material_matches_rule with access_retirement_client::check_material in access_recovery::source_validation_requests_only_the_next_comparison
    assert((actual is CompareSuppliedDigest) == (need_digest && kind is Provided));
}

}
