use cma_core_store::create_admission::rules::{
    create_credential, create_deadline, create_fence, create_is_admitted, create_kind, create_source, home_allocation, home_debt,
    names, one_comparison, one_new_cleanup, pins_first_image, reservation_cleanup, supplied_credential_is_own, CreateCredential, CreateSource, HomeDebt,
    ProposedCreate, SuppliedCredential,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn each_create_names_its_operation() {
        let prepared = create_kind(true);
        let cold = create_kind(false);
        assert(prepared is ClaimPreparedSandbox && cold is ProvisionSandbox); // checks create_kind_rule with create_admission_client::each_create_names_its_operation in create_admission::each_create_names_its_operation
    }

    pub fn a_prepared_create_takes_the_claim_of_its_generation<C: Copy>(claim: C) {
        let own = create_source(MajorOpKind::ClaimPreparedSandbox, Some(Some(3)), Some((claim, 3)));
        let older = create_source(MajorOpKind::ClaimPreparedSandbox, Some(Some(3)), Some((claim, 2)));
        let bare = create_source::<C>(MajorOpKind::ClaimPreparedSandbox, Some(Some(3)), None);
        let zero = create_source(MajorOpKind::ClaimPreparedSandbox, Some(Some(0)), Some((claim, 0)));
        let unnamed = create_source(MajorOpKind::ClaimPreparedSandbox, Some(None), Some((claim, 3)));
        let unbound = create_source(MajorOpKind::ClaimPreparedSandbox, None, Some((claim, 3)));
        let cold = create_source(MajorOpKind::ProvisionSandbox, None, Some((claim, 3)));
        let running = create_source(MajorOpKind::ProvisionSandbox, Some(Some(3)), Some((claim, 3)));
        let revive = create_source(MajorOpKind::ReviveSandbox, None, Some((claim, 3)));
        assert(own == Some(CreateSource { generation: 3, claim: Some(claim) }) && cold == Some(CreateSource::<C> { generation: 1, claim: None }) && older is None && bare is None && zero is None && unnamed is None && unbound is None && running is None && revive is None); // checks create_source_rule with create_admission_client::a_prepared_create_takes_the_claim_of_its_generation in create_admission::a_prepared_create_takes_the_claim_of_its_generation
    }

    pub fn a_prepared_create_follows_its_warm_receiver() {
        let first = create_fence(MajorOpKind::ProvisionSandbox, 1, None);
        let alone = create_fence(MajorOpKind::ClaimPreparedSandbox, 1, None);
        let next = create_fence(MajorOpKind::ClaimPreparedSandbox, 1, Some(7));
        let cold = create_fence(MajorOpKind::ProvisionSandbox, 1, Some(7));
        let zero = create_fence(MajorOpKind::ClaimPreparedSandbox, 1, Some(0));
        let last = create_fence(MajorOpKind::ClaimPreparedSandbox, 1, Some(0x7fff_ffff_ffff_fffd));
        let far = create_fence(MajorOpKind::ClaimPreparedSandbox, 1, Some(0x7fff_ffff_ffff_fffe));
        let most = create_fence(MajorOpKind::ClaimPreparedSandbox, 1, Some(u64::MAX));
        assert(first == Some(1u64) && alone == Some(1u64) && next == Some(8u64) && last == Some(0x7fff_ffff_ffff_fffeu64) && cold is None && zero is None && far is None && most is None); // checks create_fence_rule with create_admission_client::a_prepared_create_follows_its_warm_receiver in create_admission::a_prepared_create_follows_its_warm_receiver
    }

    pub fn only_a_held_cold_create_waits_longer() {
        let plain = create_deadline(MajorOpKind::ProvisionSandbox, 1000, None);
        let held = create_deadline(MajorOpKind::ProvisionSandbox, 1000, Some(500));
        let prepared = create_deadline(MajorOpKind::ClaimPreparedSandbox, 1000, Some(500));
        let far = create_deadline(MajorOpKind::ProvisionSandbox, 1000, Some(i64::MAX));
        assert(plain == Some(1000i64) && held == Some(1500i64) && prepared == Some(1000i64) && far is None); // checks create_deadline_rule with create_admission_client::only_a_held_cold_create_waits_longer in create_admission::only_a_held_cold_create_waits_longer
    }

    pub fn a_create_is_admitted_only_with_its_own_operation_and_row<K, F: Copy + FnOnce(&K, &K) -> bool>(
        id: &str, owner: &str, other: &str, own: &K, foreign: &K, same: F,
    )
        requires
            other@ != id@, other@ != owner@, other@ != "provisioning"@,
            same.requires((own, own)), one_comparison(same, own, own), same.ensures((own, own), true),
            same.requires((foreign, own)), one_comparison(same, foreign, own), same.ensures((foreign, own), false),
    {
        let row = ProposedCreate { sandbox_id: id, owner, status: SandboxStatus::Provisioning, row_id: Some(id), row_owner: Some(owner), row_status: Some("provisioning"), operation: own };
        let admitted = create_is_admitted(&row, own, same);
        let changed = create_is_admitted(&ProposedCreate { operation: foreign, ..row }, own, same);
        let ended = create_is_admitted(&ProposedCreate { status: SandboxStatus::Failed, ..row }, own, same);
        let elsewhere = create_is_admitted(&ProposedCreate { row_id: Some(other), ..row }, own, same);
        let sold = create_is_admitted(&ProposedCreate { row_owner: Some(other), ..row }, own, same);
        let started = create_is_admitted(&ProposedCreate { row_status: Some(other), ..row }, own, same);
        let bare = create_is_admitted(&ProposedCreate { row_status: None, ..row }, own, same);
        assert(admitted && !changed && !ended && !elsewhere && !sold && !started && !bare); // checks create_admitted_rule with create_admission_client::a_create_is_admitted_only_with_its_own_operation_and_row in create_admission::a_create_is_admitted_only_with_its_own_operation_and_row
    }

    pub fn only_a_cold_create_pins_its_first_image() {
        let cold = pins_first_image(MajorOpKind::ProvisionSandbox);
        let prepared = pins_first_image(MajorOpKind::ClaimPreparedSandbox);
        assert(cold && !prepared); // checks first_image_rule with create_admission_client::only_a_cold_create_pins_its_first_image in create_admission::only_a_cold_create_pins_its_first_image
    }

    pub fn a_managed_credential_is_guarded() {
        let managed = create_credential(true);
        let supplied = create_credential(false);
        assert(managed is Guarded && supplied is Supplied); // checks create_credential_rule with create_admission_client::a_managed_credential_is_guarded in create_admission::a_managed_credential_is_guarded
    }

    pub fn only_the_named_supplied_credential_is_used<S, A, FS: Copy + FnOnce(&S, &S) -> bool, FA: Copy + FnOnce(&A, &A) -> bool>(
        id: &str, owner: &str, other: &str, source: &S, moved: &S, authority: &A, older: &A, same_source: FS, same_authority: FA,
    )
        requires
            other@ != id@, other@ != owner@,
            same_source.requires((source, source)), one_comparison(same_source, source, source), same_source.ensures((source, source), true),
            same_source.requires((moved, source)), one_comparison(same_source, moved, source), same_source.ensures((moved, source), false),
            same_authority.requires((authority, authority)), one_comparison(same_authority, authority, authority), same_authority.ensures((authority, authority), true),
            same_authority.requires((older, authority)), one_comparison(same_authority, older, authority), same_authority.ensures((older, authority), false),
    {
        let unread_source = |stored: &S, named: &S| -> (same: bool) requires false, { true };
        let unread_authority = |stored: &A, named: &A| -> (same: bool) requires false, { true };
        let named = SuppliedCredential { sandbox_id: id, owner, source, authority };
        let own = supplied_credential_is_own(&SuppliedCredential { sandbox_id: id, owner, source, authority }, &named, same_source, same_authority, true, true);
        let elsewhere = supplied_credential_is_own(&SuppliedCredential { sandbox_id: other, owner, source, authority }, &named, unread_source, unread_authority, true, true);
        let sold = supplied_credential_is_own(&SuppliedCredential { sandbox_id: id, owner: other, source, authority }, &named, unread_source, unread_authority, true, true);
        let changed = supplied_credential_is_own(&SuppliedCredential { sandbox_id: id, owner, source: moved, authority }, &named, same_source, unread_authority, true, true);
        let rotated = supplied_credential_is_own(&SuppliedCredential { sandbox_id: id, owner, source, authority: older }, &named, same_source, same_authority, true, true);
        let secret = supplied_credential_is_own(&SuppliedCredential { sandbox_id: id, owner, source, authority }, &named, same_source, same_authority, false, true);
        let routed = supplied_credential_is_own(&SuppliedCredential { sandbox_id: id, owner, source, authority }, &named, same_source, same_authority, true, false);
        assert(own && !elsewhere && !sold && !changed && !rotated && !secret && !routed); // checks supplied_credential_rule with create_admission_client::only_the_named_supplied_credential_is_used in create_admission::only_the_named_supplied_credential_is_used
    }

    pub fn a_rollback_releases_exactly_the_home_it_can_name<R: Copy, N: Copy>(receipt: R, native: N) {
        let released = home_debt(true, Some(receipt), Some(native), MajorOpKind::ProvisionSandbox);
        let confirmed = home_debt(false, Some(receipt), Some(native), MajorOpKind::ClaimPreparedSandbox);
        let reserved = home_debt::<R, N>(false, None, Some(native), MajorOpKind::ProvisionSandbox);
        let sent = home_debt::<R, N>(false, None, None, MajorOpKind::ProvisionSandbox);
        let unnamed = home_debt::<R, N>(false, None, None, MajorOpKind::ClaimPreparedSandbox);
        assert(released is None && confirmed == HomeDebt::<R, N>::Confirmed(receipt) && reserved == HomeDebt::<R, N>::Reservation(native) && sent is Dispatched && unnamed is Unnamed); // checks home_debt_rule with create_admission_client::a_rollback_releases_exactly_the_home_it_can_name in create_admission::a_rollback_releases_exactly_the_home_it_can_name
    }

    pub fn a_confirmed_home_is_released_by_its_own_allocation(member: &str, sandbox: &str, storage: &str, generation: &str) {
        let native = home_allocation(Some((Some(member), sandbox)), (storage, generation));
        let nameless = home_allocation(Some((None, sandbox)), (storage, generation));
        let stored = home_allocation(None, (storage, generation));
        assert(native is Some && (native->0).0@ == member@ && (native->0).1@ == sandbox@ && nameless is None && stored is Some && (stored->0).0@ == storage@ && (stored->0).1@ == generation@); // checks home_allocation_rule with create_admission_client::a_confirmed_home_is_released_by_its_own_allocation in create_admission::a_confirmed_home_is_released_by_its_own_allocation
    }

    pub fn a_recorded_cleanup_keeps_its_members<C: Copy, F: FnOnce() -> C>(recorded: C, fresh: Ghost<C>, begin: F)
        requires begin.requires(()), begin.ensures((), fresh@), one_new_cleanup(None::<C>, begin),
    {
        let unread = || -> (cleanup: C) requires false, { recorded };
        let kept = reservation_cleanup(Some(recorded), unread);
        let begun = reservation_cleanup(None, begin);
        assert(kept == recorded && begun == fresh@); // checks reservation_cleanup_rule with create_admission_client::a_recorded_cleanup_keeps_its_members in create_admission::a_recorded_cleanup_keeps_its_members
    }

    #[allow(unused_imports)]
    use cma_core_store::create_admission::rules::*;

    /// The same inputs have one answer.
    proof fn create_is_admitted_has_one_answer<K, Call2: FnOnce(&K, &K) -> bool>(
        create: &ProposedCreate<'_, K>, expected: &K, same_operation: Call2, one: bool, other: bool,
    )
        requires
            same_operation.requires((create.operation, expected)) && one_comparison(same_operation, create.operation, expected),
            create_admitted_rule(create, expected, same_operation, one),
            create_admitted_rule(create, expected, same_operation, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn supplied_credential_is_own_has_one_answer<S, A, Call2: FnOnce(&S, &S) -> bool, Call3: FnOnce(&A, &A) -> bool>(
        stored: &SuppliedCredential<'_, S, A>, expected: &SuppliedCredential<'_, S, A>, same_source: Call2, same_authority: Call3, fits_source: bool, fits_connection: bool, one: bool, other: bool,
    )
        requires
            reads_source(stored, expected) ==> same_source.requires((stored.source, expected.source))
                && one_comparison(same_source, stored.source, expected.source),
            reads_authority(stored, expected, same_source) ==> same_authority.requires((stored.authority, expected.authority))
                && one_comparison(same_authority, stored.authority, expected.authority),
            supplied_credential_rule(stored, expected, same_source, same_authority, fits_source, fits_connection, one),
            supplied_credential_rule(stored, expected, same_source, same_authority, fits_source, fits_connection, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn reservation_cleanup_has_one_answer<C, Call1: FnOnce() -> C>(
        recorded: Option<C>, begin: Call1, one: C, other: C,
    )
        requires
            recorded is None ==> begin.requires(()), one_new_cleanup(recorded, begin),
            reservation_cleanup_rule(recorded, begin, one),
            reservation_cleanup_rule(recorded, begin, other),
        ensures
            one == other,
    {
    }

    pub fn only_the_expected_text_names_a_row(own: &str, other: &str)
        requires other@ != own@,
    {
        let named = names(Some(own), own);
        let foreign = names(Some(other), own);
        let bare = names(None, own);
        assert(named && !foreign && !bare); // checks create_row_text_rule with create_admission_client::only_the_expected_text_names_a_row in create_admission::a_create_is_admitted_only_with_its_own_operation_and_row
    }
}
