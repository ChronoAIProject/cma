verus! {
    pub open spec fn retirement_origin_fence_rule(
        stored: StoredRetirementFence,
        current: u64,
        result: Result<u64, InvalidRetirementFence>,
    ) -> bool {
        match result {
            Ok(fence) => (stored == StoredRetirementFence::Absent && fence == current)
                || (exists |original: i64| stored == StoredRetirementFence::Integer(original)
                    && original as int == fence as int),
            Err(error) => match error {
                InvalidRetirementFence::Negative(original) =>
                    stored == StoredRetirementFence::Integer(original) && original < 0,
                InvalidRetirementFence::Other => stored == StoredRetirementFence::Other,
            },
        }
    }

    pub open spec fn retirement_seal_lineage_rule(
        sealed: RetirementSealIdentity<'_>,
        parent: RetirementSealIdentity<'_>,
        kind: MajorOpKind,
        matches: bool,
    ) -> bool {
        matches == (kind == MajorOpKind::RetireSandbox
            && 1 <= sealed.fence <= parent.fence
            && (sealed.sandbox@, sealed.owner@, sealed.operation@)
                == (parent.sandbox@, parent.owner@, parent.operation@))
    }

    pub open spec fn retirement_seal_slot_rule(
        sealed_fence: u64,
        origin_fence: u64,
        released: Option<bool>,
        matches: bool,
    ) -> bool {
        matches == ((released, origin_fence) == (Some(true), sealed_fence))
    }

    pub open spec fn retirement_publication_source_rule(
        fence: FenceCheck,
        lease: Option<&ActiveOpLease>,
        status: SandboxStatus,
        expected: &str,
        source: RetirementPublicationSource<'_>,
    ) -> bool {
        let owns = fence == FenceCheck::Current && lease is Some
            && cma_sandbox_domain::lease::lease_facts(lease->0).1 == MajorOpKind::RetireSandbox
            && cma_sandbox_domain::lease::lease_facts(lease->0).0 == expected@;
        match source {
            RetirementPublicationSource::StaleFence => fence == FenceCheck::StaleFence,
            RetirementPublicationSource::Superseded => fence != FenceCheck::StaleFence
                && !(owns && (status == SandboxStatus::Retired || status == SandboxStatus::Retiring)),
            RetirementPublicationSource::Retired(found) => owns
                && lease == Some(found) && status == SandboxStatus::Retired,
            RetirementPublicationSource::Retiring(found) => owns
                && lease == Some(found) && status == SandboxStatus::Retiring,
        }
    }

    pub open spec fn retirement_signed_revision_rule(previous: i64, next: Option<i64>) -> bool {
        match next {
            None => previous == i64::MAX,
            Some(revision) => revision as int == previous as int + 1,
        }
    }

    pub open spec fn retirement_publication_write_rule(
        observed: TransitionOutcome,
        step: RetirementPublicationWrite,
    ) -> bool {
        match step {
            RetirementPublicationWrite::RecordEvent => observed == TransitionOutcome::Applied,
            RetirementPublicationWrite::StaleFence => observed == TransitionOutcome::StaleFence,
            RetirementPublicationWrite::Superseded => observed == TransitionOutcome::Superseded,
        }
    }

    pub open spec fn retirement_debt_matches_rule(
        reference: RetirementDebtIdentity<'_>,
        candidate: RetirementDebtIdentity<'_>,
        matches: bool,
    ) -> bool {
        matches == ((reference.key@, reference.kind, reference.fence)
            == (candidate.key@, candidate.kind, candidate.fence))
    }

    pub open spec fn retirement_origin_matches_rule(
        sealed: RetirementSealIdentity<'_>,
        recorded: RetirementSealIdentity<'_>,
        matches: bool,
    ) -> bool {
        matches == ((sealed.sandbox@, sealed.owner@, sealed.operation@, sealed.fence)
            == (recorded.sandbox@, recorded.owner@, recorded.operation@, recorded.fence))
    }

    pub open spec fn retirement_supplement_key_rule(stored: Option<&str>, candidate: &str, matches: bool) -> bool {
        matches == (stored is Some && stored->0@ == candidate@)
    }

    pub open spec fn retirement_finality_step_rule(
        observation: RetirementFinality, step: RetirementFinalityStep,
    ) -> bool {
        match step {
            RetirementFinalityStep::ReadPoolCleanup => observation == RetirementFinality::DebtsClosed(true),
            RetirementFinalityStep::ReadArchive => observation == RetirementFinality::PoolCleanupPending(false),
            RetirementFinalityStep::Publish => observation == RetirementFinality::ArchivePending(false),
            RetirementFinalityStep::Pending =>
                observation == RetirementFinality::DebtsClosed(false)
                    || observation == RetirementFinality::PoolCleanupPending(true)
                    || observation == RetirementFinality::ArchivePending(true),
        }
    }

    pub open spec fn retirement_pool_claim_key_rule(
        sandbox: &str, owner: &str, key: (&str, &str, CompensationDebtKind),
    ) -> bool {
        (key.0@, key.1@) == (sandbox@, owner@)
            && key.2 == CompensationDebtKind::PoolClaimCleanup
    }

    pub open spec fn retirement_write_key_rule(
        sandbox: &str, fence: u64, key: (&str, u64, SandboxStatus),
    ) -> bool {
        key.0@ == sandbox@ && key.1 == fence && key.2 == SandboxStatus::Retiring
    }

    pub open spec fn retirement_aggregate_revision_rule(previous: u64, next: Option<u64>) -> bool {
        match next {
            None => previous == u64::MAX,
            Some(revision) => revision as int == previous as int + 1,
        }
    }

    pub open spec fn retirement_reference_names(
        reference: cma_sandbox_domain::outbox_debt::DebtRef,
        candidate: RetirementDebtIdentity<'_>,
    ) -> bool {
        (reference.key@, reference.kind, Some(reference.origin_fence))
            == (candidate.key@, candidate.kind, candidate.fence)
    }

    pub open spec fn retirement_debt_group_contains_rule(
        group: &ExpectedDebtGroup,
        candidate: RetirementDebtIdentity<'_>,
        found: bool,
    ) -> bool {
        found == (match group {
            ExpectedDebtGroup::Debts { debts } =>
                exists|index: int| 0 <= index < debts@.len()
                    && retirement_reference_names(#[trigger] debts@[index], candidate),
            ExpectedDebtGroup::NoEffect { .. } => false,
        })
    }

    pub open spec fn retirement_home_release_expected_rule(
        groups: &ExpectedDebtGroups,
        key: &str,
        admitted_fence: u64,
        found: bool,
    ) -> bool {
        retirement_debt_group_contains_rule(&groups.home, RetirementDebtIdentity {
            key,
            kind: CompensationDebtKind::HomeStorageRelease,
            fence: Some(admitted_fence),
        }, found)
    }

    pub open spec fn retirement_credential_debt_route_rule(
        groups: &ExpectedDebtGroups,
        candidate: RetirementDebtIdentity<'_>,
        sealed: RetirementSealIdentity<'_>,
        origin: Option<RetirementSealIdentity<'_>>,
        route: RetirementCredentialDebtRoute,
    ) -> bool {
        let expected = retirement_debt_group_contains_rule(&groups.credential, candidate, true);
        let same_origin = origin is Some && retirement_origin_matches_rule(sealed, origin->0, true);
        match route {
            RetirementCredentialDebtRoute::Expected => expected,
            RetirementCredentialDebtRoute::ReadSupplement => !expected && same_origin,
            RetirementCredentialDebtRoute::Refuse => !(expected || same_origin),
        }
    }

    #[verifier::prophetic]
    pub open spec fn retirement_supplement_contains_rule<'a, T, F: Fn(&'a T) -> bool>(
        keys: &'a [T],
        matches_key: F,
        found: bool,
    ) -> bool {
        found == (exists|i: int| 0 <= i < keys@.len()
            && #[trigger] matches_key.ensures((&keys@[i],), true))
    }

    #[verifier::prophetic]
    pub open spec fn retirement_seal_retained_rule<E, F: FnOnce() -> Result<u64, E>>(
        sealed: RetirementSealIdentity<'_>,
        parent: RetirementSealIdentity<'_>,
        kind: MajorOpKind,
        origin_fence: F,
        released: Option<bool>,
        retained: Result<bool, E>,
    ) -> bool {
        if retirement_seal_lineage_rule(sealed, parent, kind, true) {
            exists |origin: Result<u64, E>| #[trigger] origin_fence.ensures((), origin) && match origin {
                Ok(fence) => retained == Ok::<bool, E>(retirement_seal_slot_rule(sealed.fence, fence, released, true)),
                Err(refusal) => retained == Err::<bool, E>(refusal),
            }
        } else {
            retained == Ok::<bool, E>(false)
        }
    }

    /// The admitted fence has one reading, its refusal included, and only for the own parent.
    #[verifier::prophetic]
    pub open spec fn retirement_seal_answers<E, F: FnOnce() -> Result<u64, E>>(
        sealed: RetirementSealIdentity<'_>, parent: RetirementSealIdentity<'_>, kind: MajorOpKind, origin_fence: F,
    ) -> bool {
        retirement_seal_lineage_rule(sealed, parent, kind, true) ==> crate::rules::answers_one_result(origin_fence)
    }

    /// Every stored key has one comparison.
    #[verifier::prophetic]
    pub open spec fn supplement_answers<'a, T, F: Fn(&'a T) -> bool>(keys: &'a [T], matches_key: F) -> bool {
        &&& forall|i: int| 0 <= i < keys@.len() ==> #[trigger] matches_key.requires((&keys@[i],))
        &&& forall|i: int| 0 <= i < keys@.len() && #[trigger] matches_key.ensures((&keys@[i],), false)
            ==> !matches_key.ensures((&keys@[i],), true)
    }
}
