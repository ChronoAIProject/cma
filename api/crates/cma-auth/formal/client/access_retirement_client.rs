use cma_auth::access_retirement::*;
use cma_auth::person_access::StoredAccess;
use cma_auth::retirement_custody::{
    connection_matches, custody, generation_floor, issuance_digest, issuance_mint_id,
    issuance_mint_rule, issuance_reference, material_authority, material_matches, one_mint_answer,
    owned_material, revival, Connection, Custody, Inventory, Local, Material, MaterialKind,
    MaterialSource, Reference, Row,
};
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
    let actual = material_matches(if accepts { Some(kind) } else { None }, route, valid, digest);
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

proof fn issuance_mint_id_has_one_answer<'a, F: FnOnce(&'a [u8]) -> bool>(
    bytes: &'a [u8], parse: F, one: bool, other: bool,
)
    requires
        one_mint_answer(bytes@, parse),
        issuance_mint_rule(bytes@, parse, one),
        issuance_mint_rule(bytes@, parse, other),
    ensures one == other,
{
}

pub fn check_authority(
    hash: &[u8], id: &[u8], version: i64, expiry: &str, valid_id: bool, endpoint: Option<(usize, bool, bool)>,
) {
    let managed = material_authority(MaterialSource::Managed, id, version, expiry);
    let binding = material_authority(MaterialSource::Binding { valid_id, endpoint }, id, version, expiry);
    let supplied = material_authority(MaterialSource::Provided(hash), id, version, expiry);
    let ghost prefix = seq![112u8,114u8,111u8,118u8,105u8,100u8,101u8,100u8,45u8].is_prefix_of(id@);
    let ghost allowed = prefix && version == 1 && expiry@.len() == 0;
    let digest = issuance_digest(hash);
    assert((managed is Some) == (expiry@.len() > 0));
    let ghost usable = endpoint is None || ((endpoint->0).0 > 0 && (endpoint->0).0 <= 4096
        && !(endpoint->0).1 && !(endpoint->0).2);
    assert(binding is Some ==> allowed && valid_id && usable);
    assert(allowed && digest && id@.skip(9) == hash@ && valid_id && usable ==> binding is Some);
    assert((supplied is Some) == (allowed && digest && id@.skip(9) == hash@)); // checks material_authority_rule with access_retirement_client::check_authority in access_recovery::authority_checks_every_source_before_reading_material
}

pub fn check_owner(actual: (&str, &str), expected: (&str, &str), same: bool, source: bool, link: bool) {
    let ghost paired = actual.0@ == expected.0@ && actual.1@ == expected.1@;
    let compare = owned_material(actual, expected, None, None, None);
    let first = owned_material(actual, expected, Some(same), None, None);
    let next = owned_material(actual, expected, Some(same), Some(source), None);
    let end = owned_material(actual, expected, Some(same), Some(source), Some(link));
    assert((compare is CompareSources) == paired);
    assert((first is CheckSource) == (paired && same));
    assert((next is CheckConnection) == (paired && same && source)); // checks owned_material_rule with access_retirement_client::check_owner in access_recovery::foreign_rows_stop_before_source_or_route
    assert((end is Accept) == (paired && same && source && link));
}

pub fn check_connection(f: Connection, valid: bool) {
    let first = connection_matches(f, None);
    let end = connection_matches(f, Some(valid));
    let ghost pair = f.selected is Some && f.route_id is Some
        && (f.selected->0).0@ == f.github@ && (f.selected->0).1@ == f.route_id->0@;
    let ghost absent = f.selected is None && f.route_id is None;
    let ghost need = match (f.required, f.attached) {
        (None, None) => true,
        (Some((r, a)), Some((n, b))) => r@ == n@ && a == b,
        _ => false,
    };
    assert((first is None) == pair);
    assert(end == Some(absent || (pair && valid && need))); // checks connection_rule with access_retirement_client::check_connection in access_recovery::selection_and_repository_must_both_match
}

pub fn check_floor(revision: Option<u64>, last: Option<u64>) {
    let floor = generation_floor(revision, last);
    let ghost expected = match (revision, last) {
        (Some(v), _) => v, (_, Some(v)) => v, _ => 0u64,
    };
    assert(floor == expected); // checks generation_floor_rule with access_retirement_client::check_floor in access_recovery::reference_and_revival_share_the_floor
}

pub fn check_reference(id: &str, digest: &[u8; 32], floor: u64, generation: u64, last: Option<u64>) {
    let start = issuance_reference(Some(id), Some(digest), Some(floor), last, generation, None);
    let end = issuance_reference(Some(id), Some(digest), Some(floor), last, generation, Some(digest));
    assert((start is HashConsent) == (generation > floor));
    assert((end is Selected) == (generation > floor)); // checks issuance_reference_rule with access_retirement_client::check_reference in access_recovery::reference_and_revival_share_the_floor
    assert(end is Selected ==> end == Reference::Selected(id));
}

pub fn check_revival<S, T, C>(source: &S, services: &[T], selected: Option<&C>, revision: Option<u64>, last: Option<u64>, generation: u64) {
    let guard = revival(source, services, selected, revision, last, generation);
    let floor = generation_floor(revision, last);
    assert(guard.scope == (source, services, selected, floor));
    assert(guard.generation == generation); // checks revival_rule with access_retirement_client::check_revival in access_recovery::reference_and_revival_share_the_floor
}

}
