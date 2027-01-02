verus! {
    /// A comparator cannot approve and refuse the same retained pair.
    #[verifier::prophetic]
    pub open spec fn retained_comparison_single_answer<T, F: FnOnce(T, T) -> bool>(
        same: F, pair: (T, T),
    ) -> bool {
        !(same.ensures(pair, true) && same.ensures(pair, false))
    }
    pub open spec fn retained_provider_counter_binding(
        attempt: StoredCounter,
        generation: StoredCounter,
        expected_attempt: u32,
        expected_generation: u64,
        accepted: bool,
    ) -> bool {
        let attempt_matches = (attempt is Missing && expected_attempt == 0)
            || (attempt matches StoredCounter::Signed(value)
                && value as int == expected_attempt as int);
        let generation_matches = generation matches StoredCounter::Signed(value)
            && value as int == expected_generation as int;
        accepted == (attempt_matches && generation_matches)
    }

    pub open spec fn permit_action_rule(action: RuntimeTransitionAction, result: PermitAction) -> bool {
        (action is Suspend && result is Suspend) || (action is Resume && result is Resume)
    }

    pub open spec fn provider_permit_view_rule(
        permit: &RuntimeTransitionPermit<RuntimeHandle>, view: ProviderPermit<'_>,
    ) -> bool {
        &&& permit_action_rule(permit.action, view.action)
        &&& view.operation_id@ == permit.operation_id@
        &&& view.runtime_id@ == permit.runtime.0@
        &&& view.generation == permit.generation
        &&& view.controller_uid@ == permit.controller_uid@
        &&& view.resource_version@ == permit.resource_version@
    }

    pub open spec fn expected_forward_permit_rule(
        operation: &str, action: RuntimeTransitionAction, runtime: &str,
        generation: Option<u64>, controller: &str, expected: ExpectedProviderPermit<'_>,
    ) -> bool {
        &&& permit_action_rule(action, expected.action)
        &&& (expected.operation_id@, expected.runtime_id@, expected.generation, expected.controller_uid@)
            == (operation@, runtime@, generation, controller@)
    }

    pub open spec fn provider_permit_binding(
        permit: &ProviderPermit<'_>,
        expected: &ExpectedProviderPermit<'_>,
        accepted: bool,
    ) -> bool {
        accepted == provider_permit_authorized(permit, expected)
    }

    pub open spec fn provider_permit_authorized(
        permit: &ProviderPermit<'_>, expected: &ExpectedProviderPermit<'_>,
    ) -> bool {
        let retained_identity = (permit.operation_id@, permit.runtime_id@, permit.controller_uid@);
        let expected_identity = (expected.operation_id@, expected.runtime_id@, expected.controller_uid@);
        retained_identity == expected_identity && permit.action == expected.action
            && expected.generation == Some(permit.generation) && permit.resource_version@.len() > 0
    }

    pub open spec fn revive_resume_permit_matches_result(
        stored: &ProviderPermit<'_>,
        outgoing: &ProviderPermit<'_>,
        dispatched: bool,
        rollback: bool,
        accepted: bool,
    ) -> bool {
        accepted == resume_permit_authorized(stored, outgoing, dispatched, rollback)
    }

    pub open spec fn resume_permit_authorized(
        stored: &ProviderPermit<'_>, outgoing: &ProviderPermit<'_>, dispatched: bool, rollback: bool,
    ) -> bool {
        let stored_provider = (stored.runtime_id@, stored.generation, stored.controller_uid@);
        let outgoing_provider = (outgoing.runtime_id@, outgoing.generation, outgoing.controller_uid@);
        !dispatched && !rollback
            && stored.action is Resume && outgoing.action is Resume
            && stored_provider == outgoing_provider
            && stored.operation_id@ == outgoing.operation_id@
            && stored.resource_version@.len() > 0
            && stored.resource_version@ == outgoing.resource_version@
    }

    pub open spec fn fresh_revive_resume_rule(
        stored: &ProviderPermit<'_>,
        expected: &ExpectedProviderPermit<'_>,
        outgoing: &ProviderPermit<'_>,
        dispatched: bool,
        rollback: bool,
        accepted: bool,
    ) -> bool {
        accepted == (provider_permit_authorized(stored, expected)
            && resume_permit_authorized(stored, outgoing, dispatched, rollback))
    }

    pub open spec fn revive_publication_rule(
        observed: &RevivePublication<'_>,
        expected: &ExpectedRevivePublication<'_>,
        accepted: bool,
    ) -> bool {
        let observations = (observed.payload@, observed.runtime@, observed.generation);
        let request = (expected.payload@, expected.runtime@, expected.generation);
        let original_image = observed.image matches Some(image) && image@ == expected.image@;
        let retained_home = expected.home matches Some(home) && home@ == observed.home@;
        let repeats_boot = expected.previous_boot matches Some(boot) && boot@ == observed.boot@;
        accepted == (observations == request && original_image && retained_home && !repeats_boot)
    }

    pub open spec fn loss_rollback_path_rule(
        phase: Option<&str>,
        receipt: Option<&str>,
        dispatch_present: bool,
        permit_present: bool,
        suspend_present: bool,
        path: LossRollbackPath,
    ) -> bool {
        let terminal = (phase matches Some(text) && text@ == "fencing_rollback"@)
            && receipt is Some;
        let untouched = !dispatch_present && !permit_present && !suspend_present;
        match path {
            LossRollbackPath::Refused => !terminal,
            LossRollbackPath::Unlaunched => terminal && untouched,
            LossRollbackPath::Dispatched => terminal && !untouched,
        }
    }

    pub open spec fn unlaunched_loss_rollback_rule(
        facts: &UnlaunchedLossRollback<'_>,
        accepted: bool,
    ) -> bool {
        let original_cause = facts.cause matches Some(text) && text@ == "deadline"@;
        let original_image = facts.stored_image matches Some(image) && image@ == facts.source_image@;
        let predecessor = facts.source_generation matches Some(generation)
            && generation == facts.home_generation && generation < facts.high_water;
        accepted == (original_cause && original_image && predecessor)
    }

    pub open spec fn dispatched_loss_rollback_rule(
        facts: &DispatchedLossRollback<'_>,
        accepted: bool,
    ) -> bool {
        let settled_generation = facts.stopped_generation == Some(facts.home_generation)
            && facts.home_generation == facts.high_water && facts.stopped_boot is None;
        let dispatch_matches = (facts.dispatch_home@, facts.dispatch_runtime@)
            == (facts.home_identity@, facts.stopped_runtime@) && facts.dispatch_boot@.len() > 0;
        let predecessor = facts.permit_action is Resume && facts.permit_runtime@ == facts.stopped_runtime@
            && facts.permit_generation < facts.home_generation;
        accepted == (settled_generation && dispatch_matches && predecessor)
    }

    pub open spec fn revive_credential_generation_rule(current: u64, admitted: u64, accepted: bool) -> bool {
        accepted == (admitted as int == current as int + 1)
    }

    pub open spec fn revive_source_authority_rule(
        retained: &RetainedReviveSource<'_>,
        requested: &ReviveAllocation<'_>,
        accepted: bool,
    ) -> bool {
        let current_allocation = (retained.allocation_id@, retained.generation_high_water)
            == (requested.allocation_id@, requested.generation) && !retained.runtime_present;
        let predecessor = retained.binding_generation matches Some(generation)
            && generation == retained.home_source_generation && generation < requested.generation;
        let claim_fence = requested.claim matches Some(claim)
            && (claim.uid@, claim.resource_version@) == (retained.claim.uid@, retained.claim.resource_version@);
        let controller_fence = requested.controller_uid is None
            || (requested.controller_uid matches Some(uid) && uid@ == retained.controller_uid@);
        accepted == (current_allocation && predecessor && claim_fence && controller_fence)
    }

    pub open spec fn pause_source_authority_rule(
        retained: &RetainedPauseSource<'_>,
        target: &PauseReplayTarget<'_>,
        accepted: bool,
    ) -> bool {
        let same_runtime = (retained.runtime_id@, retained.home_identity@)
            == (target.runtime_id@, target.home_identity@)
            && (retained.boot_id matches Some(boot) && boot@ == target.boot_id@);
        let same_generation = retained.binding_generation == Some(retained.generation_high_water)
            && target.generation == retained.generation_high_water;
        let same_image = retained.stored_image matches Some(image) && image@ == retained.runtime_image@;
        accepted == (same_runtime && same_generation && same_image)
    }

    pub open spec fn next_credential_generation_rule(stored: u64, next: Option<u64>) -> bool {
        match next {
            Some(generation) => generation as int == stored as int + 1,
            None => stored == u64::MAX,
        }
    }

    #[verifier::prophetic]
    pub open spec fn issued_revive_observations_one_answer<M: FnOnce() -> bool, X: FnOnce() -> Option<u64>>(
        admitted: u64, generation: u64, material: M, expiry: X,
    ) -> bool {
        generation == admitted ==> {
            &&& material.requires(())
            &&& (material.ensures((), true) || material.ensures((), false))
            &&& !(material.ensures((), true) && material.ensures((), false))
            &&& (material.ensures((), true) ==> {
                &&& expiry.requires(())
                &&& (exists|value: Option<u64>| #[trigger] expiry.ensures((), value))
                &&& (forall|left: Option<u64>, right: Option<u64>|
                    #[trigger] expiry.ensures((), left) && #[trigger] expiry.ensures((), right)
                        ==> left == right)
            })
        }
    }

    #[verifier::prophetic]
    pub open spec fn issued_revive_credential_rule<M: FnOnce() -> bool, X: FnOnce() -> Option<u64>>(
        admitted: u64, generation: u64, material: M, expiry: X, deadline: i64, accepted: bool,
    ) -> bool {
        accepted <==> generation == admitted && deadline >= 0 && material.ensures((), true)
            && (exists|value: Option<u64>| #[trigger] expiry.ensures((), value)
                && (value matches Some(expires) && expires as int > deadline as int / 1_000))
    }

    pub open spec fn loss_rollback_evidence_rule<S, H, D, P>(
        path: LossRollbackPath, source: Option<S>, home: Option<H>, dispatch: Option<D>, permit: Option<P>,
        evidence: LossRollbackEvidence<S, H, D, P>,
    ) -> bool {
        let retained = source is Some && home is Some;
        let sent = dispatch is Some && permit is Some;
        match evidence {
            LossRollbackEvidence::Unlaunched { source: kept, home: held } =>
                path is Unlaunched && source == Some(kept) && home == Some(held),
            LossRollbackEvidence::Dispatched { source: kept, home: held, dispatch: sent_dispatch, permit: sent_permit } =>
                path is Dispatched && source == Some(kept) && home == Some(held)
                    && dispatch == Some(sent_dispatch) && permit == Some(sent_permit),
            LossRollbackEvidence::Incomplete => path is Refused
                || (path is Unlaunched && !retained)
                || (path is Dispatched && (!retained || !sent)),
        }
    }
}
