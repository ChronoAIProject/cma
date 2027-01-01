use cma_core_store::sandbox_transactions::image_update_admission::rules::AdmissionFence;
use cma_core_store::sandbox_transactions::image_update_followup_rules::StoredOwnerEpoch;
use cma_core_store::sandbox_transactions::image_update_request_rules::{
    active_update_admitted, admission_fence, carries_home_recovery, direct_or_followup, evidence_write, followup_continues, home_is_kept,
    intent_write, judged, one_comparison, one_comparison_of, one_fence, one_judgement, kept_request_step, open_followup, original_runtime_admitted, owner_epoch_is_current,
    paused_update_admitted, row_epoch, single_judgement, stored_intent_admitted, target_generation, update_names_complete,
    ActiveRequest, ContinuedRequest, EvidenceWrite, IntentWrite, KeptHome, KeptRequest, KeptRequestStep, ObservedSandbox,
    OriginalRuntime, PausedRequest, PublishedRevive, UpdateNames,
};
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    fn names<'a>(request_id: &'a str, first_leg_id: &'a str, original_image: &'a str, target_image: &'a str) -> (names: UpdateNames<'a>)
        ensures names == (UpdateNames { request_id, first_leg_id, original_image, target_image }),
    {
        UpdateNames { request_id, first_leg_id, original_image, target_image }
    }

    pub fn a_request_and_its_images_differ<F: Copy + Fn(&str) -> bool>(request: &str, leg: &str, original: &str, target: &str, mutable: &str, immutable: F)
        requires
            request@.len() > 0, leg@.len() > 0, request@ != leg@, original@ != target@, original@ != mutable@,
            forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
            judged(immutable, original@, true), judged(immutable, target@, true), judged(immutable, mutable@, false),
    {
        let own = update_names_complete(names(request, leg, original, target), immutable);
        let same_name = update_names_complete(names(request, request, original, target), immutable);
        let same_image = update_names_complete(names(request, leg, original, original), immutable);
        let moving = update_names_complete(names(request, leg, original, mutable), immutable);
        assert(own && !same_name && !same_image && !moving); // checks update_names_rule with image_update_request_client::a_request_and_its_images_differ in image_update_request::a_request_names_two_images
    }

    pub fn a_stored_request_has_the_fence_of_its_revive<F: Copy + Fn(&str) -> bool>(request: &str, leg: &str, original: &str, target: &str, fence: i64, immutable: F)
        requires
            request@.len() > 0, leg@.len() > 0, request@ != leg@, original@ != target@, fence > 0,
            forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
            judged(immutable, original@, true), judged(immutable, target@, true),
    {
        let own = stored_intent_admitted(names(request, leg, original, target), fence, immutable);
        let unfenced = stored_intent_admitted(names(request, leg, original, target), 0, immutable);
        let unnamed = stored_intent_admitted(names(request, request, original, target), fence, immutable);
        assert(own && !unfenced && !unnamed); // checks stored_intent_rule with image_update_request_client::a_stored_request_has_the_fence_of_its_revive in image_update_request::a_stored_request_needs_its_revive
    }

    pub fn only_a_paused_sandbox_starts_with_a_revive<F: Copy + Fn(&str) -> bool>(request: &str, leg: &str, original: &str, target: &str, immutable: F)
        requires
            request@.len() > 0, leg@.len() > 0, request@ != leg@, original@ != target@,
            forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
            judged(immutable, original@, true), judged(immutable, target@, true),
    {
        let asked = PausedRequest { request_id: request, first_leg_id: leg, target_image: target };
        let own = paused_update_admitted(SandboxStatus::Paused, asked, Some(original), immutable);
        let active = paused_update_admitted(SandboxStatus::Active, asked, Some(original), immutable);
        let unretained = paused_update_admitted(SandboxStatus::Paused, asked, None, immutable);
        let same = paused_update_admitted(SandboxStatus::Paused, asked, Some(target), immutable);
        assert(own && !active && !unretained && !same); // checks paused_update_rule with image_update_request_client::only_a_paused_sandbox_starts_with_a_revive in image_update_request::only_a_paused_sandbox_starts_with_a_revive
    }

    pub fn an_epoch_names_the_row(epoch: i64)
        requires epoch != 0,
    {
        let without = row_epoch(0);
        let own = row_epoch(epoch);
        assert(without is None && own == Some(epoch)); // checks row_epoch_rule with image_update_request_client::an_epoch_names_the_row in image_update_request::a_request_without_an_epoch_needs_a_row_without_one
    }

    pub fn only_an_applied_write_is_stored() {
        let applied = intent_write(TransitionOutcome::Applied);
        let stale = intent_write(TransitionOutcome::StaleFence);
        let superseded = intent_write(TransitionOutcome::Superseded);
        assert(applied is Stored && stale is Conflict && superseded is Busy); // checks intent_write_rule with image_update_request_client::only_an_applied_write_is_stored in image_update_request::an_unwritten_request_names_its_reason
    }

    pub fn an_absent_field_is_removed(value: u64) {
        let stored = evidence_write(Some(value));
        let absent = evidence_write(None::<u64>);
        assert(stored == EvidenceWrite::Store(value) && absent is Remove); // checks evidence_write_rule with image_update_request_client::an_absent_field_is_removed in image_update_request::an_absent_field_is_removed
    }

    pub fn only_a_rotating_sandbox_takes_the_recovery() {
        let rotating = carries_home_recovery(SandboxStatus::Rotating);
        let reviving = carries_home_recovery(SandboxStatus::Reviving);
        assert(rotating && !reviving); // checks carried_recovery_rule with image_update_request_client::only_a_rotating_sandbox_takes_the_recovery in image_update_request::only_a_rotating_sandbox_takes_the_recovery
    }

    pub fn a_target_continues_only_after_a_revive(target: &str) {
        let own = open_followup(SandboxStatus::Active, Some(target), Some(MajorOpKind::ReviveSandbox));
        let settled = open_followup(SandboxStatus::Active, None, None);
        let reviving = open_followup(SandboxStatus::Reviving, Some(target), Some(MajorOpKind::ReviveSandbox));
        let paused = open_followup(SandboxStatus::Active, Some(target), Some(MajorOpKind::PauseSandbox));
        let unnumbered = open_followup(SandboxStatus::Active, Some(target), None);
        assert(own == Ok::<Option<&str>, ()>(Some(target)) && settled == Ok::<Option<&str>, ()>(None) && reviving == Ok::<Option<&str>, ()>(None) && paused is Err && unnumbered is Err); // checks open_followup_rule with image_update_request_client::a_target_continues_only_after_a_revive in image_update_request::a_recorded_target_continues_after_its_revive
    }

    pub fn only_the_unchanged_active_sandbox_is_updated<S, E: Copy + FnOnce(&S, &S) -> bool, F: Copy + FnOnce(&str) -> bool>(
        name: &str, empty: &str, image: &str, mutable: &str, row: &S, other: &S, same: E, immutable: F,
    )
        requires
            name@.len() > 0, empty@.len() == 0,
            same.requires((row, row)), one_comparison(same, row, row), same.ensures((row, row), true),
            same.requires((row, other)), one_comparison(same, row, other), same.ensures((row, other), false),
            immutable.requires((image,)), one_judgement(immutable, image), immutable.ensures((image,), true),
            immutable.requires((mutable,)), one_judgement(immutable, mutable), immutable.ensures((mutable,), false),
    {
        let asked = ActiveRequest { request_id: name, operation_id: name, target_image: image, owner_member: name, owner_epoch: 3, admitted_at_ms: 1 };
        let idle = ObservedSandbox { sandbox: row, status: SandboxStatus::Active, operation: None::<&u8>, pending_credential: None::<&u8> };
        let own = active_update_admitted(&idle, row, asked, same, immutable);
        let changed = active_update_admitted(&idle, other, asked, same, immutable);
        let moving = active_update_admitted(&idle, row, ActiveRequest { target_image: mutable, ..asked }, same, immutable);
        let unowned = active_update_admitted(&idle, row, ActiveRequest { owner_epoch: 0, ..asked }, same, immutable);
        let unnamed = active_update_admitted(&idle, row, ActiveRequest { owner_member: empty, ..asked }, same, immutable);
        let busy = active_update_admitted(&ObservedSandbox { sandbox: row, status: SandboxStatus::Active, operation: Some(&1u8), pending_credential: None::<&u8> }, row, asked, same, immutable);
        let rotating = active_update_admitted(&ObservedSandbox { sandbox: row, status: SandboxStatus::Active, operation: None::<&u8>, pending_credential: Some(&1u8) }, row, asked, same, immutable);
        let paused = active_update_admitted(&ObservedSandbox { sandbox: row, status: SandboxStatus::Paused, operation: None::<&u8>, pending_credential: None::<&u8> }, row, asked, same, immutable);
        assert(own && !changed && !moving && !unowned && !unnamed && !busy && !rotating && !paused); // checks active_update_rule with image_update_request_client::only_the_unchanged_active_sandbox_is_updated in image_update_request::only_an_unchanged_active_sandbox_is_updated
    }

    pub fn a_row_without_an_epoch_has_the_first(epoch: u64)
        requires 1 < epoch <= i64::MAX,
    {
        let own = owner_epoch_is_current(StoredOwnerEpoch::Signed(epoch as i64), epoch);
        let next = owner_epoch_is_current(StoredOwnerEpoch::Signed(epoch as i64), 1);
        let first = owner_epoch_is_current(StoredOwnerEpoch::Missing, 1);
        let missing = owner_epoch_is_current(StoredOwnerEpoch::Missing, epoch);
        let damaged = owner_epoch_is_current(StoredOwnerEpoch::Other, 1);
        let unsigned = owner_epoch_is_current(StoredOwnerEpoch::Signed(0), 0);
        assert(own && !next && first && !missing && !damaged && !unsigned); // checks owner_epoch_rule with image_update_request_client::a_row_without_an_epoch_has_the_first in image_update_request::the_row_keeps_the_owner_epoch
    }

    pub fn the_replaced_runtime_is_booted<F: Copy + FnOnce(&str) -> bool>(
        runtime_id: &str, boot: &str, empty: &str, image: &str, mutable: &str, target: &str, immutable: F,
    )
        requires
            runtime_id@.len() > 0, boot@.len() > 0, empty@.len() == 0, image@ != target@, mutable@ != target@,
            immutable.requires((image,)), one_judgement(immutable, image), immutable.ensures((image,), true),
            immutable.requires((mutable,)), one_judgement(immutable, mutable), immutable.ensures((mutable,), false),
    {
        let row = OriginalRuntime { runtime_id, boot_id: Some(boot), generation: Some(4), image };
        let own = original_runtime_admitted(Some(row), target, immutable);
        let moving = original_runtime_admitted(Some(OriginalRuntime { image: mutable, ..row }), target, immutable);
        let same = original_runtime_admitted(Some(row), image, immutable);
        let unbooted = original_runtime_admitted(Some(OriginalRuntime { boot_id: None, ..row }), target, immutable);
        let empty_boot = original_runtime_admitted(Some(OriginalRuntime { boot_id: Some(empty), ..row }), target, immutable);
        let unnumbered = original_runtime_admitted(Some(OriginalRuntime { generation: Some(0), ..row }), target, immutable);
        let missing = original_runtime_admitted(None, target, immutable);
        assert(own && !moving && !same && !unbooted && !empty_boot && !unnumbered && !missing); // checks original_runtime_rule with image_update_request_client::the_replaced_runtime_is_booted in image_update_request::the_replaced_runtime_is_booted_and_numbered
    }

    pub fn only_a_missing_target_continues_directly<'a, E, F: Copy + FnOnce(&'a str) -> Result<bool, E>>(
        target: &'a str, other: &'a str, broken: &'a str, compare: F, Ghost(error): Ghost<E>,
    )
        requires
            compare.requires((target,)), one_comparison_of(compare, target), compare.ensures((target,), Ok(true)),
            compare.requires((other,)), one_comparison_of(compare, other), compare.ensures((other,), Ok(false)),
            compare.requires((broken,)), one_comparison_of(compare, broken), compare.ensures((broken,), Err(error)),
    {
        let unread = |target: &'a str| -> (admitted: Result<bool, E>) requires false, { Ok(false) };
        let direct = direct_or_followup(None, unread);
        let own = direct_or_followup(Some(target), compare);
        let foreign = direct_or_followup(Some(other), compare);
        let failed = direct_or_followup(Some(broken), compare);
        assert(direct == Ok::<bool, E>(true) && own == Ok::<bool, E>(true) && foreign == Ok::<bool, E>(false) && failed == Err::<bool, E>(error)); // checks direct_or_followup_rule with image_update_request_client::only_a_missing_target_continues_directly in image_update_request::a_request_continues_only_as_itself
    }

    pub fn a_request_continues_only_as_itself<E, A: FnOnce() -> Result<i64, E>, B: FnOnce() -> Result<i64, E>, C: Copy + FnOnce() -> Result<i64, E>>(
        request: &str, leg: &str, operation: &str, original: &str, target: &str, other: &str, first: A, later: B, unread: C, Ghost(error): Ghost<E>,
    )
        requires
            other@ != request@, other@ != leg@, other@ != operation@, other@ != original@, other@ != target@,
            first.requires(()), one_fence(first), first.ensures((), Ok(4)),
            later.requires(()), one_fence(later), later.ensures((), Ok(5)),
            unread.requires(()), one_fence(unread), unread.ensures((), Err(error)),
    {
        let intent = names(request, leg, original, target);
        let revive = PublishedRevive { kind: MajorOpKind::ReviveSandbox, operation_id: leg, fence: 6, committed_phase: Some("executing"), result_fence: Some(6) };
        let asked = ContinuedRequest { recorded_target: target, request_id: request, operation_id: operation, target_image: target, derived_operation_id: operation, running_image: original };
        let own = followup_continues(intent, 4, revive, asked, first);
        let refenced = followup_continues(intent, 4, revive, asked, later);
        let failed = followup_continues(intent, 4, revive, asked, unread);
        let foreign = followup_continues(intent, 4, revive, ContinuedRequest { request_id: other, ..asked }, unread);
        let underived = followup_continues(intent, 4, revive, ContinuedRequest { operation_id: other, ..asked }, unread);
        let moved = followup_continues(intent, 4, revive, ContinuedRequest { running_image: other, ..asked }, unread);
        let replaced = followup_continues(intent, 4, PublishedRevive { operation_id: other, ..revive }, asked, unread);
        let open = followup_continues(intent, 4, PublishedRevive { committed_phase: None, ..revive }, asked, unread);
        let stale = followup_continues(intent, 4, PublishedRevive { result_fence: Some(5), ..revive }, asked, unread);
        let pause = followup_continues(intent, 4, PublishedRevive { kind: MajorOpKind::PauseSandbox, ..revive }, asked, unread);
        let ghost no = Ok::<bool, E>(false);
        assert(own == Ok::<bool, E>(true) && refenced == no && failed == Err::<bool, E>(error) && foreign == no && underived == no && moved == no && replaced == no && open == no && stale == no && pause == no); // checks followup_continues_rule with image_update_request_client::a_request_continues_only_as_itself in image_update_request::a_request_continues_only_as_itself
    }

    pub fn an_update_keeps_a_bound_home(uid: &str, version: &str, empty: &str)
        requires uid@.len() > 0, version@.len() > 0, empty@.len() == 0,
    {
        let bound = KeptHome { released: false, receipt: Some(&1u8), claim_uid: Some(uid), claim_version: Some(version) };
        let own = home_is_kept(Some(bound));
        let released = home_is_kept(Some(KeptHome { released: true, ..bound }));
        let unbound = home_is_kept(Some(KeptHome { receipt: None, ..bound }));
        let unnamed = home_is_kept(Some(KeptHome { claim_uid: Some(empty), ..bound }));
        let unversioned = home_is_kept(Some(KeptHome { claim_version: Some(empty), ..bound }));
        let unclaimed = home_is_kept(Some(KeptHome { claim_uid: None, ..bound }));
        let missing = home_is_kept(None::<KeptHome<'_, u8>>);
        assert(own && !released && !unbound && !unnamed && !unversioned && !unclaimed && !missing); // checks kept_home_rule with image_update_request_client::an_update_keeps_a_bound_home in image_update_request::an_update_needs_its_home
    }

    pub fn the_target_takes_an_unused_generation(used: u64)
        requires 3 < used < u64::MAX,
    {
        let reserved = target_generation(used, Some(3));
        let running = target_generation(3, Some(used));
        let unnumbered = target_generation(used, None);
        let last = target_generation(3, Some(u64::MAX));
        assert(reserved == Some((used + 1) as u64) && running == reserved && unnumbered == reserved && last is None); // checks target_generation_rule with image_update_request_client::the_target_takes_an_unused_generation in image_update_request::the_target_takes_an_unused_generation
    }

    pub fn a_continued_update_starts_its_request(target: &str, other: &str, at: &str)
        requires target@ != other@,
    {
        let open = KeptRequest { target_version: target, completed_at: None, failed_at: None, failure: None::<&u8> };
        let own = kept_request_step(Some(target), target, Some(open));
        let fresh = kept_request_step(None, target, Some(open));
        let unkept = kept_request_step(Some(target), target, None::<KeptRequest<'_, u8>>);
        let foreign = kept_request_step(Some(target), target, Some(KeptRequest { target_version: other, ..open }));
        let completed = kept_request_step(Some(target), target, Some(KeptRequest { completed_at: Some(at), ..open }));
        let failed = kept_request_step(Some(target), target, Some(KeptRequest { failed_at: Some(at), ..open }));
        let refused = kept_request_step(Some(target), target, Some(KeptRequest { failure: Some(&1u8), ..open }));
        assert(own is Start && fresh is Keep && unkept is Keep && foreign is Keep && completed is Refuse && failed is Refuse && refused is Refuse); // checks kept_request_rule with image_update_request_client::a_continued_update_starts_its_request in image_update_request::a_continued_update_starts_its_request
    }

    pub fn the_fence_keeps_its_answer() {
        let current = admission_fence(FenceCheck::Current);
        let stale = admission_fence(FenceCheck::StaleFence);
        let superseded = admission_fence(FenceCheck::Superseded);
        assert(current is Current && stale is Stale && superseded is Superseded); // checks admission_fence_rule with image_update_request_client::the_fence_keeps_its_answer in image_update_request::the_fence_keeps_its_answer
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::image_update_request_rules::*;

    /// The same inputs have one answer.
    proof fn update_names_complete_has_one_answer<Call1: Fn(&str) -> bool>(
        names: UpdateNames<'_>, immutable: Call1, one: bool, other: bool,
    )
        requires
            forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
            update_names_rule(names, immutable, one),
            update_names_rule(names, immutable, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn stored_intent_admitted_has_one_answer<Call2: Fn(&str) -> bool>(
        names: UpdateNames<'_>, first_leg_fence: i64, immutable: Call2, one: bool, other: bool,
    )
        requires
            forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
            stored_intent_rule(names, first_leg_fence, immutable, one),
            stored_intent_rule(names, first_leg_fence, immutable, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn paused_update_admitted_has_one_answer<Call3: Fn(&str) -> bool>(
        status: SandboxStatus, request: PausedRequest<'_>, original_image: Option<&str>, immutable: Call3, one: bool, other: bool,
    )
        requires
            forall|image: &str| immutable.requires((image,)), single_judgement(immutable),
            paused_update_rule(status, request, original_image, immutable, one),
            paused_update_rule(status, request, original_image, immutable, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn active_update_admitted_has_one_answer<S, L, C, Call3: FnOnce(&S, &S) -> bool, Call4: FnOnce(&str) -> bool>(
        observed: &ObservedSandbox<'_, S, L, C>, expected: &S, request: ActiveRequest<'_>, same: Call3, immutable: Call4, one: bool, other: bool,
    )
        requires
            same.requires((observed.sandbox, expected)), one_comparison(same, observed.sandbox, expected),
            immutable.requires((request.target_image,)), one_judgement(immutable, request.target_image),
            active_update_rule(observed, expected, request, same, immutable, one),
            active_update_rule(observed, expected, request, same, immutable, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn original_runtime_admitted_has_one_answer<Call2: FnOnce(&str) -> bool>(
        runtime: Option<OriginalRuntime<'_>>, target_image: &str, immutable: Call2, one: bool, other: bool,
    )
        requires
            runtime matches Some(runtime) ==> immutable.requires((runtime.image,)) && one_judgement(immutable, runtime.image),
            original_runtime_rule(runtime, target_image, immutable, one),
            original_runtime_rule(runtime, target_image, immutable, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn direct_or_followup_has_one_answer<'a, E, Call1: FnOnce(&'a str) -> Result<bool, E>>(
        recorded_target: Option<&'a str>, stored_request: Call1, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            recorded_target matches Some(target) ==> stored_request.requires((target,)) && one_comparison_of(stored_request, target),
            direct_or_followup_rule(recorded_target, stored_request, one),
            direct_or_followup_rule(recorded_target, stored_request, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn followup_continues_has_one_answer<E, Call4: FnOnce() -> Result<i64, E>>(
        intent: UpdateNames<'_>, first_leg_fence: i64, revive: PublishedRevive<'_>, request: ContinuedRequest<'_>, origin_fence: Call4, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            origin_fence.requires(()), one_fence(origin_fence),
            followup_continues_rule(intent, first_leg_fence, revive, request, origin_fence, one),
            followup_continues_rule(intent, first_leg_fence, revive, request, origin_fence, other),
        ensures
            one == other,
    {
    }
}
