use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::{RuntimeTransitionAction, RuntimeTransitionPermit};
use cma_core_store::retained_provider_readback::rules::{
    expected_forward_permit, permit_action, provider_permit_view,
    dispatched_loss_rollback_matches, fresh_revive_resume, loss_rollback_path, provider_permit_matches,
    revive_resume_permit_matches,
    retained_provider_counters_match, revive_credential_generation_matches,
    revive_publication_matches, unlaunched_loss_rollback_matches, DispatchedLossRollback,
    ExpectedProviderPermit, ExpectedRevivePublication, LossRollbackPath, PermitAction,
    ProviderPermit, RevivePublication, StoredCounter, UnlaunchedLossRollback,
};
use cma_core_store::retained_provider_readback::rules::{
    pause_source_authority_matches, PauseReplayTarget, RetainedPauseSource,
};
use cma_core_store::retained_provider_readback::rules::{
    revive_source_authority_matches, ProviderClaimVersion, RetainedReviveSource, ReviveAllocation,
};
use cma_core_store::retained_provider_readback::rules::{
    loss_rollback_evidence, next_credential_generation, LossRollbackEvidence,
};
use vstd::prelude::*;

verus! {
    pub fn issued_revive_material_covers_the_admission(
        admitted: u64, generation: u64, exact: bool, observed: Option<u64>, deadline: i64,
    ) {
        use cma_core_store::retained_provider_readback::rules::issued_revive_credential_matches;
        let material = || -> (same: bool) ensures same == exact, { exact };
        let expiry = || -> (value: Option<u64>) ensures value == observed, { observed };
        proof {
            assert(material.requires(()));
            assert(material.ensures((), exact));
            assert(!material.ensures((), !exact));
            assert(expiry.requires(()));
            assert(expiry.ensures((), observed));
            assert forall |left: Option<u64>, right: Option<u64>|
                #[trigger] expiry.ensures((), left) && #[trigger] expiry.ensures((), right)
                implies left == right by {}
        }
        let actual = issued_revive_credential_matches(admitted, generation, material, expiry, deadline);
        let wrong_generation = issued_revive_credential_matches(7, 8,
            || -> (same: bool) requires false, { true },
            || -> (value: Option<u64>) requires false, { Some(9) }, 1_999);
        let foreign_material = issued_revive_credential_matches(7, 7,
            || -> (same: bool) ensures !same, { false },
            || -> (value: Option<u64>) requires false, { Some(9) }, 1_999);
        let exact_material = || -> (same: bool) ensures same, { true };
        let boundary_expiry = || -> (value: Option<u64>) ensures value == Some(1u64), { Some(1) };
        proof {
            assert(exact_material.ensures((), true));
            assert(boundary_expiry.ensures((), Some(1u64)));
            assert forall |left: Option<u64>, right: Option<u64>|
                #[trigger] boundary_expiry.ensures((), left) && #[trigger] boundary_expiry.ensures((), right)
                implies left == right by {}
        }
        let boundary = issued_revive_credential_matches(7, 7, exact_material, boundary_expiry, 1_999);
        let ghost expected = admitted == generation && exact && deadline >= 0
            && (observed matches Some(expires) && expires as int > deadline as int / 1_000);
        assert(actual == expected && !wrong_generation && !foreign_material && !boundary); // checks issued_revive_credential_rule with retained_provider_readback_client::issued_revive_material_covers_the_admission in retained_provider_readback::issued_revive_material_requires_exact_generation_and_later_expiry
    }

    proof fn issued_revive_credential_has_one_answer<M: FnOnce() -> bool, X: FnOnce() -> Option<u64>>(
        admitted: u64, generation: u64, material: M, expiry: X, deadline: i64, one: bool, other: bool,
    )
        requires
            cma_core_store::retained_provider_readback::rules::issued_revive_observations_one_answer(admitted, generation, material, expiry),
            cma_core_store::retained_provider_readback::rules::issued_revive_credential_rule(admitted, generation, material, expiry, deadline, one),
            cma_core_store::retained_provider_readback::rules::issued_revive_credential_rule(admitted, generation, material, expiry, deadline, other),
        ensures one == other,
    {
    }

    pub fn check_retained_provider_counter_binding(
        attempt: StoredCounter,
        generation: StoredCounter,
        expected_attempt: u32,
        expected_generation: u64,
    ) {
        let accepted = retained_provider_counters_match(
            attempt, generation, expected_attempt, expected_generation,
        );
        let missing = retained_provider_counters_match(
            StoredCounter::Missing, StoredCounter::Signed(7), 0, 7,
        );
        let exact = retained_provider_counters_match(
            StoredCounter::Signed(2), StoredCounter::Signed(7), 2, 7,
        );
        let malformed = retained_provider_counters_match(
            StoredCounter::InvalidType, StoredCounter::Signed(7), 0, 7,
        );
        let negative = retained_provider_counters_match(
            StoredCounter::Signed(-1), StoredCounter::Signed(7), 0, 7,
        );
        let foreign_generation = retained_provider_counters_match(
            StoredCounter::Signed(2), StoredCounter::Signed(8), 2, 7,
        );
        assert((accepted ==> ((attempt is Missing && expected_attempt == 0) || (attempt matches StoredCounter::Signed(value) && value as int == expected_attempt as int)) && (generation matches StoredCounter::Signed(value) && value as int == expected_generation as int)) && missing && exact && !malformed && !negative && !foreign_generation); // checks retained_provider_counter_binding as retained_provider_readback_counters with retained_provider_readback_client::check_retained_provider_counter_binding in retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
    }

    pub fn check_revive_resume_permit(
        stored: &ProviderPermit<'_>,
        outgoing: &ProviderPermit<'_>,
        dispatched: bool,
        rollback: bool,
    ) {
        proof {
            reveal_strlit("v7");
            reveal_strlit("v8");
        }
        let accepted = revive_resume_permit_matches(stored, outgoing, dispatched, rollback);
        let original = ProviderPermit {
            operation_id: "resume",
            action: PermitAction::Resume,
            runtime_id: "runtime",
            generation: 7,
            controller_uid: "controller",
            resource_version: "v7",
        };
        let changed = ProviderPermit {
            action: PermitAction::Resume,
            resource_version: "v8",
            ..original
        };
        let exact = revive_resume_permit_matches(&original, &original, false, false);
        let version_drift = revive_resume_permit_matches(&original, &changed, false, false);
        let has_dispatch = revive_resume_permit_matches(&original, &original, true, false);
        let has_rollback = revive_resume_permit_matches(&original, &original, false, true);
        let ghost supplied_pair = accepted ==> !dispatched && !rollback
            && stored.operation_id@ == outgoing.operation_id@
            && stored.runtime_id@ == outgoing.runtime_id@
            && stored.generation == outgoing.generation
            && stored.controller_uid@ == outgoing.controller_uid@
            && stored.resource_version@ == outgoing.resource_version@
            && stored.action is Resume && outgoing.action is Resume;
        assert(supplied_pair && exact && !version_drift && !has_dispatch && !has_rollback); // checks revive_resume_permit_matches_result with retained_provider_readback_client::check_revive_resume_permit in retained_provider_readback::fresh_revive_resume_requires_the_same_provider_version_and_empty_dispatch
    }

    pub fn check_permit_action() {
        let pause = permit_action(RuntimeTransitionAction::Suspend);
        let revive = permit_action(RuntimeTransitionAction::Resume);
        assert(pause is Suspend && revive is Resume); // checks permit_action_rule with retained_provider_readback_client::check_permit_action in retained_provider_readback::each_runtime_transition_keeps_its_permit_action
    }

    pub fn check_fresh_revive_resume(runtime: &str, foreign: &str, version: &str)
        requires runtime@ != foreign@, version@.len() > 0,
    {
        let stored = ProviderPermit {
            operation_id: runtime, action: PermitAction::Resume, runtime_id: runtime,
            generation: 7, controller_uid: runtime, resource_version: version,
        };
        let expected = ExpectedProviderPermit {
            operation_id: runtime, action: PermitAction::Resume, runtime_id: runtime,
            generation: Some(7), controller_uid: runtime,
        };
        let other_controller = ExpectedProviderPermit { controller_uid: foreign, action: PermitAction::Resume, ..expected };
        let no_generation = ExpectedProviderPermit { generation: None, action: PermitAction::Resume, ..expected };
        let other_outgoing = ProviderPermit { runtime_id: foreign, action: PermitAction::Resume, ..stored };
        let accepted = fresh_revive_resume(&stored, &expected, &stored, false, false);
        let wrong_held = fresh_revive_resume(&stored, &other_controller, &stored, false, false);
        let no_held_generation = fresh_revive_resume(&stored, &no_generation, &stored, false, false);
        let wrong_outgoing = fresh_revive_resume(&stored, &expected, &other_outgoing, false, false);
        let already_dispatched = fresh_revive_resume(&stored, &expected, &stored, true, false);
        assert(accepted && !wrong_held && !no_held_generation && !wrong_outgoing && !already_dispatched); // checks fresh_revive_resume_rule with retained_provider_readback_client::check_fresh_revive_resume in retained_provider_readback::fresh_revive_resume_requires_the_same_provider_version_and_empty_dispatch
    }

    pub fn check_provider_permit_view(permit: &RuntimeTransitionPermit<RuntimeHandle>) {
        let view = provider_permit_view(permit);
        let ghost exact = (view.operation_id@, view.runtime_id@, view.generation, view.controller_uid@, view.resource_version@)
            == (permit.operation_id@, permit.runtime.0@, permit.generation, permit.controller_uid@, permit.resource_version@)
            && (view.action is Resume <==> permit.action is Resume);
        assert(exact); // checks provider_permit_view_rule with retained_provider_readback_client::check_provider_permit_view in retained_provider_readback::the_permit_view_keeps_all_provider_coordinates
    }

    pub fn check_expected_forward_permit(
        operation: &str, action: RuntimeTransitionAction, runtime: &str, generation: Option<u64>, controller: &str,
    ) {
        let expected = expected_forward_permit(operation, action, runtime, generation, controller);
        let ghost exact = expected.operation_id@ == operation@ && expected.runtime_id@ == runtime@
            && expected.generation == generation && expected.controller_uid@ == controller@
            && (expected.action is Suspend <==> action is Suspend);
        assert(exact); // checks expected_forward_permit_rule with retained_provider_readback_client::check_expected_forward_permit in retained_provider_readback::the_forward_request_keeps_the_original_optional_generation
    }

    pub fn check_provider_permit_binding(
        permit: &ProviderPermit<'_>,
        expected: &ExpectedProviderPermit<'_>,
    ) {
        proof {
            reveal_strlit("operation");
            reveal_strlit("runtime");
            reveal_strlit("controller");
            reveal_strlit("version");
            reveal_strlit("");
        }
        let required = ExpectedProviderPermit {
            operation_id: "operation",
            action: PermitAction::Resume,
            runtime_id: "runtime",
            generation: Some(7),
            controller_uid: "controller",
        };
        let original = ProviderPermit {
            operation_id: "operation",
            action: PermitAction::Resume,
            runtime_id: "runtime",
            generation: 7,
            controller_uid: "controller",
            resource_version: "version",
        };
        let blank_version = ProviderPermit {
            operation_id: "operation",
            action: PermitAction::Resume,
            runtime_id: "runtime",
            generation: 7,
            controller_uid: "controller",
            resource_version: "",
        };
        let wrong_action = ProviderPermit {
            operation_id: "operation",
            action: PermitAction::Suspend,
            runtime_id: "runtime",
            generation: 7,
            controller_uid: "controller",
            resource_version: "version",
        };
        let accepted = provider_permit_matches(permit, expected);
        let exact = provider_permit_matches(&original, &required);
        let blank = provider_permit_matches(&blank_version, &required);
        let opposite = provider_permit_matches(&wrong_action, &required);
        assert((accepted ==> permit.operation_id@ == expected.operation_id@ && permit.action == expected.action && permit.runtime_id@ == expected.runtime_id@ && expected.generation == Some(permit.generation) && permit.controller_uid@ == expected.controller_uid@ && permit.resource_version@.len() > 0) && exact && !blank && !opposite); // checks provider_permit_binding as retained_provider_permit_binding with retained_provider_readback_client::check_provider_permit_binding in retained_provider_readback::retained_forward_permit_binds_provider_authority
    }

    pub fn check_revive_publication(
        observed: &RevivePublication<'_>,
        expected: &ExpectedRevivePublication<'_>,
    ) {
        proof {
            reveal_strlit("payload");
            reveal_strlit("runtime");
            reveal_strlit("previous-boot");
            reveal_strlit("replacement-boot");
            reveal_strlit("image");
            reveal_strlit("home");
        }
        let dispatch = RevivePublication {
            payload: "payload",
            runtime: "runtime",
            boot: "replacement-boot",
            generation: 9,
            image: Some("image"),
            home: "home",
        };
        let required = ExpectedRevivePublication {
            payload: "payload",
            runtime: "runtime",
            previous_boot: Some("previous-boot"),
            generation: 9,
            image: "image",
            home: Some("home"),
        };
        let accepted = revive_publication_matches(observed, expected);
        let replacement = revive_publication_matches(&dispatch, &required);
        let old_boot = revive_publication_matches(
            &dispatch,
            &ExpectedRevivePublication { previous_boot: Some("replacement-boot"), ..required },
        );
        let missing_home = revive_publication_matches(
            &dispatch,
            &ExpectedRevivePublication { home: None, ..required },
        );
        let ghost exact_authority = observed.payload@ == expected.payload@
            && observed.runtime@ == expected.runtime@
            && observed.generation == expected.generation
            && (observed.image matches Some(image) && image@ == expected.image@)
            && (expected.home matches Some(home) && home@ == observed.home@)
            && !(expected.previous_boot matches Some(boot) && boot@ == observed.boot@);
        assert(accepted == exact_authority && replacement && !old_boot && !missing_home); // checks revive_publication_rule as retained_revive_publication_authority with retained_provider_readback_client::check_revive_publication in retained_provider_readback::revive_publication_requires_the_exact_retained_dispatch
    }
    pub fn check_loss_rollback_path(
        phase: Option<&str>, receipt: Option<&str>, dispatch: bool, permit: bool, suspend: bool,
    ) {
        proof { reveal_strlit("fencing_rollback"); }
        let path = loss_rollback_path(phase, receipt, dispatch, permit, suspend);
        let untouched = loss_rollback_path(Some("fencing_rollback"), Some(""), false, false, false);
        let suspend_only = loss_rollback_path(Some("fencing_rollback"), Some(""), false, false, true);
        let no_receipt = loss_rollback_path(Some("fencing_rollback"), None, true, true, false);
        let ghost terminal = (phase matches Some(text) && text@ == "fencing_rollback"@) && receipt is Some;
        let ghost exact_path = (path is Refused) == !terminal
            && (path is Unlaunched) == (terminal && !dispatch && !permit && !suspend)
            && (path is Dispatched) == (terminal && (dispatch || permit || suspend));
        assert(exact_path && untouched is Unlaunched && suspend_only is Dispatched && no_receipt is Refused); // checks loss_rollback_path_rule as retained_loss_rollback_path with retained_provider_readback_client::check_loss_rollback_path in retained_provider_readback::settled_loss_rollback_preserves_evidence_paths
    }

    pub fn check_unlaunched_loss_rollback(facts: &UnlaunchedLossRollback<'_>) {
        proof { reveal_strlit("deadline"); }
        let predecessor = UnlaunchedLossRollback {
            cause: Some("deadline"), stored_image: Some("image"), source_image: "image",
            source_generation: Some(4), home_generation: 4, high_water: 5,
        };
        let accepted = unlaunched_loss_rollback_matches(facts);
        let last = unlaunched_loss_rollback_matches(&predecessor);
        let current = unlaunched_loss_rollback_matches(
            &UnlaunchedLossRollback { high_water: 4, ..predecessor },
        );
        let ghost exact = facts.cause matches Some(cause) && cause@ == "deadline"@
            && (facts.stored_image matches Some(image) && image@ == facts.source_image@)
            && facts.source_generation == Some(facts.home_generation) && facts.home_generation < facts.high_water;
        assert(accepted == exact && last && !current); // checks unlaunched_loss_rollback_rule as retained_loss_rollback_unlaunched with retained_provider_readback_client::check_unlaunched_loss_rollback in retained_provider_readback::settled_loss_rollback_preserves_evidence_paths
    }

    pub fn check_dispatched_loss_rollback(facts: &DispatchedLossRollback<'_>) {
        proof { reveal_strlit("replacement"); }
        let stopped = DispatchedLossRollback {
            high_water: 5, stopped_generation: Some(5), stopped_boot: None,
            stopped_runtime: "runtime", home_generation: 5, home_identity: "home",
            dispatch_home: "home", dispatch_boot: "replacement", dispatch_runtime: "runtime",
            permit_runtime: "runtime", permit_action: PermitAction::Resume, permit_generation: 4,
        };
        let accepted = dispatched_loss_rollback_matches(facts);
        let predecessor = dispatched_loss_rollback_matches(&stopped);
        let current = dispatched_loss_rollback_matches(
            &DispatchedLossRollback { permit_generation: 5, ..stopped },
        );
        let ghost exact = facts.stopped_generation == Some(facts.high_water)
            && facts.stopped_boot is None && facts.home_generation == facts.high_water
            && facts.home_identity@ == facts.dispatch_home@ && facts.dispatch_boot@.len() > 0
            && facts.stopped_runtime@ == facts.dispatch_runtime@ && facts.permit_runtime@ == facts.dispatch_runtime@
            && facts.permit_action is Resume && facts.permit_generation < facts.high_water;
        assert(accepted == exact && predecessor && !current); // checks dispatched_loss_rollback_rule as retained_loss_rollback_dispatched with retained_provider_readback_client::check_dispatched_loss_rollback in retained_provider_readback::settled_loss_rollback_preserves_evidence_paths
    }

    pub fn check_revive_credential_generation(current: u64, admitted: u64) {
        let accepted = revive_credential_generation_matches(current, admitted);
        let successor = revive_credential_generation_matches(7, 8);
        let stale = revive_credential_generation_matches(7, 7);
        let leap = revive_credential_generation_matches(7, 9);
        let exhausted = revive_credential_generation_matches(u64::MAX, 0);
        let ghost consecutive = current < admitted && admitted as int - current as int == 1;
        assert(accepted == consecutive && successor && !stale && !leap && !exhausted); // checks revive_credential_generation_rule as retained_revive_credential_generation with retained_provider_readback_client::check_revive_credential_generation in retained_provider_readback::revive_credential_generation_requires_the_exact_successor
    }

    pub fn check_revive_source_authority(
        retained: &RetainedReviveSource<'_>,
        requested: &ReviveAllocation<'_>,
    ) {
        proof {
            reveal_strlit("allocation");
            reveal_strlit("claim");
            reveal_strlit("version");
            reveal_strlit("new-version");
        }
        let source = RetainedReviveSource {
            allocation_id: "allocation", runtime_present: false, generation_high_water: 9,
            binding_generation: Some(8), home_source_generation: 8,
            claim: ProviderClaimVersion { uid: "claim", resource_version: "version" },
            controller_uid: "controller",
        };
        let request = ReviveAllocation {
            allocation_id: "allocation", generation: 9, controller_uid: None,
            claim: Some(ProviderClaimVersion { uid: "claim", resource_version: "version" }),
        };
        let accepted = revive_source_authority_matches(retained, requested);
        let exact = revive_source_authority_matches(&source, &request);
        let wrong_version = revive_source_authority_matches(&source, &ReviveAllocation {
            claim: Some(ProviderClaimVersion { uid: "claim", resource_version: "new-version" }),
            ..request
        });
        let ghost authority = retained.allocation_id@ == requested.allocation_id@
            && retained.generation_high_water == requested.generation && !retained.runtime_present
            && retained.binding_generation == Some(retained.home_source_generation)
            && retained.home_source_generation < requested.generation
            && (requested.claim matches Some(claim) && claim.uid@ == retained.claim.uid@
                && claim.resource_version@ == retained.claim.resource_version@)
            && (requested.controller_uid is None
                || (requested.controller_uid matches Some(uid) && uid@ == retained.controller_uid@));
        assert(accepted == authority && exact && !wrong_version); // checks revive_source_authority_rule as retained_revive_source_authority with retained_provider_readback_client::check_revive_source_authority in retained_provider_readback::revive_source_requires_exact_retained_provider_authority
    }

    pub fn check_pause_source_authority(
        retained: &RetainedPauseSource<'_>,
        target: &PauseReplayTarget<'_>,
    ) {
        proof {
            reveal_strlit("boot");
            reveal_strlit("replacement");
        }
        let stopped = RetainedPauseSource {
            runtime_id: "runtime", boot_id: Some("boot"), home_identity: "home",
            binding_generation: Some(7), generation_high_water: 7,
            runtime_image: "image", stored_image: Some("image"),
        };
        let request = PauseReplayTarget {
            runtime_id: "runtime", boot_id: "boot", home_identity: "home", generation: 7,
        };
        let accepted = pause_source_authority_matches(retained, target);
        let exact = pause_source_authority_matches(&stopped, &request);
        let replacement = pause_source_authority_matches(
            &stopped, &PauseReplayTarget { boot_id: "replacement", ..request },
        );
        let ghost same_source = retained.runtime_id@ == target.runtime_id@
            && (retained.boot_id matches Some(boot) && boot@ == target.boot_id@)
            && retained.home_identity@ == target.home_identity@
            && retained.binding_generation == Some(target.generation)
            && retained.generation_high_water == target.generation
            && (retained.stored_image matches Some(image) && image@ == retained.runtime_image@);
        assert(accepted == same_source && exact && !replacement); // checks pause_source_authority_rule as retained_pause_source_authority with retained_provider_readback_client::check_pause_source_authority in retained_provider_readback::pause_source_requires_exact_retained_provider_authority
    }

    pub fn check_next_credential_generation(stored: u64) {
        let next = next_credential_generation(stored);
        let first = next_credential_generation(0);
        let exhausted = next_credential_generation(u64::MAX);
        let ghost exact = first == Some(1u64) && exhausted is None
            && (next matches Some(generation) ==> generation as int - stored as int == 1)
            && (next is None ==> stored == u64::MAX);
        assert(exact); // checks next_credential_generation_rule with retained_provider_readback_client::check_next_credential_generation in retained_provider_readback::a_renewal_names_the_exact_successor_generation
    }

    pub fn check_loss_rollback_evidence(source: u8, home: u16, dispatch: u32, permit: u64) {
        let unlaunched = loss_rollback_evidence(LossRollbackPath::Unlaunched, Some(source), Some(home), None::<u32>, None::<u64>);
        let homeless = loss_rollback_evidence(LossRollbackPath::Unlaunched, Some(source), None::<u16>, Some(dispatch), Some(permit));
        let dispatched = loss_rollback_evidence(LossRollbackPath::Dispatched, Some(source), Some(home), Some(dispatch), Some(permit));
        let unsent = loss_rollback_evidence(LossRollbackPath::Dispatched, Some(source), Some(home), None::<u32>, Some(permit));
        let unpermitted = loss_rollback_evidence(LossRollbackPath::Dispatched, Some(source), Some(home), Some(dispatch), None::<u64>);
        let sourceless = loss_rollback_evidence(LossRollbackPath::Dispatched, None::<u8>, Some(home), Some(dispatch), Some(permit));
        let refused = loss_rollback_evidence(LossRollbackPath::Refused, Some(source), Some(home), Some(dispatch), Some(permit));
        let ghost exact = unlaunched == (LossRollbackEvidence::Unlaunched::<u8, u16, u32, u64> { source, home })
            && dispatched == (LossRollbackEvidence::Dispatched { source, home, dispatch, permit })
            && homeless is Incomplete && unsent is Incomplete && unpermitted is Incomplete
            && sourceless is Incomplete && refused is Incomplete;
        assert(exact); // checks loss_rollback_evidence_rule with retained_provider_readback_client::check_loss_rollback_evidence in retained_provider_readback::loss_rollback_evidence_needs_every_record_of_its_path
    }
}
