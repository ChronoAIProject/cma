use cma_core_store::sandbox_transactions::retirement_seal::rules::{
    retirement_aggregate_revision, retirement_debt_matches, retirement_finality_step, retirement_origin_fence, retirement_origin_matches,
    retirement_publication_source, retirement_publication_write, retirement_seal_lineage,
    retirement_pool_claim_key, retirement_seal_retained, retirement_seal_slot, retirement_signed_revision,
    retirement_supplement_key, retirement_write_key,
    InvalidRetirementFence, RetirementDebtIdentity, RetirementFinality, RetirementFinalityStep, RetirementPublicationSource,
    RetirementPublicationWrite, RetirementSealIdentity, StoredRetirementFence,
};
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};
use cma_types::operation_keys::CompensationDebtKind;
use vstd::prelude::*;

verus! {
    pub fn check_retirement_origin_fence(stored: StoredRetirementFence, current: u64) {
        let observed = retirement_origin_fence(stored, current);
        let absent = retirement_origin_fence(StoredRetirementFence::Absent, 8);
        let zero = retirement_origin_fence(StoredRetirementFence::Integer(0), 8);
        let negative = retirement_origin_fence(StoredRetirementFence::Integer(-1), 8);
        let other = retirement_origin_fence(StoredRetirementFence::Other, 8);
        let ghost exact = stored == StoredRetirementFence::Absent ==> observed == Ok(current);
        assert(exact && absent == Ok(8) && zero == Ok(0) && negative == Err(InvalidRetirementFence::Negative(-1i64)) && other == Err(InvalidRetirementFence::Other)); // checks retirement_origin_fence_rule as retirement_origin_fence_rule with retirement_seal_client::check_retirement_origin_fence in retirement_seal::only_an_absent_origin_uses_the_current_fence
    }

    pub fn check_retirement_seal_lineage(
        sealed: RetirementSealIdentity<'_>,
        parent: RetirementSealIdentity<'_>,
        kind: MajorOpKind,
    ) {
        proof {
            reveal_strlit("owner");
            reveal_strlit("other");
        }
        let accepted = retirement_seal_lineage(sealed, parent, kind);
        let current = RetirementSealIdentity {
            sandbox: "sandbox", owner: "owner", operation: "retire", fence: 7,
        };
        let equal = retirement_seal_lineage(current, current, MajorOpKind::RetireSandbox);
        let predecessor = RetirementSealIdentity { fence: 6, ..current };
        let old = retirement_seal_lineage(predecessor, current, MajorOpKind::RetireSandbox);
        let foreign = RetirementSealIdentity { owner: "other", ..current };
        let refused = retirement_seal_lineage(foreign, current, MajorOpKind::RetireSandbox);
        let ghost exact = accepted == (sealed.fence > 0
            && sealed.fence <= parent.fence
            && kind == MajorOpKind::RetireSandbox
            && sealed.sandbox@ == parent.sandbox@
            && sealed.owner@ == parent.owner@
            && sealed.operation@ == parent.operation@);
        assert(exact && equal && old && !refused); // checks retirement_seal_lineage_rule as retirement_seal_lineage_rule with retirement_seal_client::check_retirement_seal_lineage in retirement_seal::seal_needs_its_parent_and_owner_slot
    }

    pub fn check_retirement_seal_slot(sealed: u64, origin: u64, released: Option<bool>) {
        let observed = retirement_seal_slot(sealed, origin, released);
        let exact = retirement_seal_slot(3, 3, Some(true));
        let wrong = retirement_seal_slot(3, 4, Some(true));
        let absent = retirement_seal_slot(3, 3, None);
        let held = retirement_seal_slot(3, 3, Some(false));
        assert((observed == (sealed == origin && released == Some(true))) && exact && !wrong && !absent && !held); // checks retirement_seal_slot_rule as retirement_seal_slot_rule with retirement_seal_client::check_retirement_seal_slot in retirement_seal::seal_needs_its_parent_and_owner_slot
    }

    pub fn check_publication_source(
        fence: FenceCheck,
        lease: Option<&ActiveOpLease>,
        status: SandboxStatus,
        requested: &str,
    ) {
        let selected = retirement_publication_source(fence, lease, status, requested);
        let missing = retirement_publication_source(
            FenceCheck::Current, None, SandboxStatus::Retiring, "retire",
        );
        let stale = retirement_publication_source(
            FenceCheck::StaleFence, None, SandboxStatus::Retired, "retire",
        );
        let ghost owns = fence == FenceCheck::Current && lease is Some
            && cma_sandbox_domain::lease::lease_facts(lease->0).1 == MajorOpKind::RetireSandbox
            && cma_sandbox_domain::lease::lease_facts(lease->0).0 == requested@;
        let ghost exact = match selected {
            RetirementPublicationSource::Retired(found) =>
                owns && lease == Some(found) && status == SandboxStatus::Retired,
            RetirementPublicationSource::Retiring(found) =>
                owns && lease == Some(found) && status == SandboxStatus::Retiring,
            RetirementPublicationSource::StaleFence => fence == FenceCheck::StaleFence,
            RetirementPublicationSource::Superseded => fence != FenceCheck::StaleFence
                && !(owns && (status == SandboxStatus::Retiring || status == SandboxStatus::Retired)),
        };
        assert(exact && missing is Superseded && stale is StaleFence); // checks retirement_publication_source_rule with retirement_seal_client::check_publication_source in retirement_seal::publication_only_accepts_the_current_retirement
    }

    pub fn check_retirement_signed_revision(previous: i64) {
        let next = retirement_signed_revision(previous);
        let signed_boundary = retirement_signed_revision(-1);
        let last = retirement_signed_revision(i64::MAX - 1);
        let overflow = retirement_signed_revision(i64::MAX);
        let ghost exact = match next {
            Some(revision) => revision as int == previous as int + 1,
            None => previous == i64::MAX,
        };
        assert(exact && signed_boundary == Some(0) && last == Some(i64::MAX) && overflow is None); // checks retirement_signed_revision_rule with retirement_seal_client::check_retirement_signed_revision in retirement_seal::retirement_revision_increases_without_wrapping
    }

    pub fn check_retirement_publication_write(observed: TransitionOutcome) {
        let step = retirement_publication_write(observed);
        let applied = retirement_publication_write(TransitionOutcome::Applied);
        let stale = retirement_publication_write(TransitionOutcome::StaleFence);
        let superseded = retirement_publication_write(TransitionOutcome::Superseded);
        let ghost exact = (step == RetirementPublicationWrite::RecordEvent) == (observed == TransitionOutcome::Applied)
            && (step == RetirementPublicationWrite::StaleFence) == (observed == TransitionOutcome::StaleFence);
        assert(exact && applied == RetirementPublicationWrite::RecordEvent && stale == RetirementPublicationWrite::StaleFence && superseded == RetirementPublicationWrite::Superseded); // checks retirement_publication_write_rule with retirement_seal_client::check_retirement_publication_write in retirement_seal::only_an_applied_write_records_the_event
    }

    pub fn check_retirement_debt_identity(
        stored: RetirementDebtIdentity<'_>,
        candidate: RetirementDebtIdentity<'_>,
    ) {
        let same = retirement_debt_matches(stored, candidate);
        let debt = RetirementDebtIdentity {
            key: "debt", kind: CompensationDebtKind::HomeStorageRelease, fence: Some(8),
        };
        let exact = retirement_debt_matches(debt, debt);
        let no_fence = retirement_debt_matches(debt, RetirementDebtIdentity { fence: None, ..debt });
        let foreign = retirement_debt_matches(debt, RetirementDebtIdentity {
            kind: CompensationDebtKind::CredentialRevoke, ..debt
        });
        let ghost meaning = same == (stored.key@ == candidate.key@ && stored.kind == candidate.kind
            && stored.fence == candidate.fence);
        assert(meaning && exact && !no_fence && !foreign); // checks retirement_debt_matches_rule with retirement_seal_client::check_retirement_debt_identity in retirement_seal::retirement_debts_use_the_exact_key_kind_and_origin
    }

    pub fn check_retirement_debt_origin(
        sealed: RetirementSealIdentity<'_>,
        recorded: RetirementSealIdentity<'_>,
    ) {
        let same = retirement_origin_matches(sealed, recorded);
        let origin = RetirementSealIdentity { sandbox: "sbx", owner: "owner", operation: "op", fence: 8 };
        let exact = retirement_origin_matches(origin, origin);
        let newer = retirement_origin_matches(origin, RetirementSealIdentity { fence: 9, ..origin });
        let ghost meaning = same == (sealed.sandbox@ == recorded.sandbox@ && sealed.owner@ == recorded.owner@
            && sealed.operation@ == recorded.operation@ && sealed.fence == recorded.fence);
        assert(meaning && exact && !newer); // checks retirement_origin_matches_rule with retirement_seal_client::check_retirement_debt_origin in retirement_seal::retirement_debts_use_the_exact_key_kind_and_origin
    }

    pub fn check_retirement_supplement_key(stored: Option<&str>, candidate: &str) {
        let same = retirement_supplement_key(stored, candidate);
        let exact = retirement_supplement_key(Some("debt"), "debt");
        let missing = retirement_supplement_key(None, "debt");
        let ghost meaning = same == (stored is Some && stored->0@ == candidate@);
        assert(meaning && exact && !missing); // checks retirement_supplement_key_rule with retirement_seal_client::check_retirement_supplement_key in retirement_seal::retirement_debts_use_the_exact_key_kind_and_origin
    }

    pub fn check_retirement_finality(observed: RetirementFinality) {
        let step = retirement_finality_step(observed);
        let debts = retirement_finality_step(RetirementFinality::DebtsClosed(true));
        let pool = retirement_finality_step(RetirementFinality::PoolCleanupPending(false));
        let archive = retirement_finality_step(RetirementFinality::ArchivePending(false));
        let pending = retirement_finality_step(RetirementFinality::ArchivePending(true));
        let ghost exact = (step == RetirementFinalityStep::ReadPoolCleanup) == (observed == RetirementFinality::DebtsClosed(true))
            && (step == RetirementFinalityStep::ReadArchive) == (observed == RetirementFinality::PoolCleanupPending(false))
            && (step == RetirementFinalityStep::Publish) == (observed == RetirementFinality::ArchivePending(false));
        assert(exact && debts == RetirementFinalityStep::ReadPoolCleanup && pool == RetirementFinalityStep::ReadArchive && archive == RetirementFinalityStep::Publish && pending == RetirementFinalityStep::Pending); // checks retirement_finality_step_rule with retirement_seal_client::check_retirement_finality in retirement_seal::retirement_waits_for_each_required_observation
    }

    pub fn check_retirement_pool_claim_key(sandbox: &str, owner: &str) {
        proof {
            reveal_strlit("sbx_10");
            reveal_strlit("owner_20");
        }
        let (selected_sandbox, selected_owner, kind) = retirement_pool_claim_key(sandbox, owner);
        let (sample_sandbox, sample_owner, sample_kind) = retirement_pool_claim_key("sbx_10", "owner_20");
        let ghost exact = selected_sandbox@ == sandbox@ && selected_owner@ == owner@
            && kind == CompensationDebtKind::PoolClaimCleanup;
        let ghost fixture = sample_sandbox@ == "sbx_10"@ && sample_owner@ == "owner_20"@
            && sample_sandbox@ != "owner_20"@ && sample_kind != CompensationDebtKind::CredentialRevoke;
        assert(exact && fixture); // checks retirement_pool_claim_key_rule with retirement_seal_client::check_retirement_pool_claim_key in retirement_seal::retirement_targets_exact_pool_debts_and_retiring_write
    }

    pub fn check_retirement_write_key(sandbox: &str, fence: u64) {
        let (selected, selected_fence, status) = retirement_write_key(sandbox, fence);
        let (_, last_fence, last_status) = retirement_write_key("sbx_10", u64::MAX);
        let ghost exact = selected@ == sandbox@ && selected_fence == fence && status == SandboxStatus::Retiring;
        assert(exact && last_fence == u64::MAX && last_status != SandboxStatus::Retired); // checks retirement_write_key_rule with retirement_seal_client::check_retirement_write_key in retirement_seal::retirement_targets_exact_pool_debts_and_retiring_write
    }

    pub fn check_retirement_aggregate_revision(previous: u64) {
        let next = retirement_aggregate_revision(previous);
        let first = retirement_aggregate_revision(0);
        let last = retirement_aggregate_revision(u64::MAX - 1);
        let overflow = retirement_aggregate_revision(u64::MAX);
        let ghost exact = match next {
            Some(revision) => revision as int == previous as int + 1,
            None => previous == u64::MAX,
        };
        assert(exact && first == Some(1) && last == Some(u64::MAX) && overflow is None); // checks retirement_aggregate_revision_rule with retirement_seal_client::check_retirement_aggregate_revision in retirement_seal::retirement_revision_increases_without_wrapping
    }

    pub fn check_retirement_seal_retained() {
        proof {
            reveal_strlit("owner");
            reveal_strlit("other");
        }
        let current = RetirementSealIdentity {
            sandbox: "sandbox", owner: "owner", operation: "retire", fence: 7,
        };
        let foreign = RetirementSealIdentity { owner: "other", ..current };
        let kind = MajorOpKind::RetireSandbox;
        let own = retirement_seal_retained(current, current, kind, || -> (r: Result<u64, u8>) ensures r == Ok::<u64, u8>(7) { Ok(7) }, Some(true));
        let held = retirement_seal_retained(current, current, kind, || -> (r: Result<u64, u8>) ensures r == Ok::<u64, u8>(7) { Ok(7) }, None);
        let late = retirement_seal_retained(current, current, kind, || -> (r: Result<u64, u8>) ensures r == Ok::<u64, u8>(6) { Ok(6) }, Some(true));
        let broken = retirement_seal_retained(current, current, kind, || -> (r: Result<u64, u8>) ensures r == Err::<u64, u8>(3) { Err(3) }, Some(true));
        let refused = retirement_seal_retained(foreign, current, kind, || -> (r: Result<u64, u8>) ensures r == Err::<u64, u8>(3) { Err(3) }, Some(true));
        let no = Ok::<bool, u8>(false);
        assert(own == Ok::<bool, u8>(true) && held == no && late == no && broken == Err::<bool, u8>(3) && refused == no); // checks retirement_seal_retained_rule as retirement_seal_retained_rule with retirement_seal_client::check_retirement_seal_retained in retirement_seal::a_seal_reads_its_origin_only_for_its_own_parent
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::retirement_seal::rules::*;

    /// The same inputs have one answer.
    proof fn retirement_seal_retained_has_one_answer<E, Call3: FnOnce() -> Result<u64, E>>(
        sealed: RetirementSealIdentity<'_>, parent: RetirementSealIdentity<'_>, kind: MajorOpKind, origin_fence: Call3, released: Option<bool>, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            retirement_seal_answers(sealed, parent, kind, origin_fence),
            retirement_seal_retained_rule(sealed, parent, kind, origin_fence, released, one),
            retirement_seal_retained_rule(sealed, parent, kind, origin_fence, released, other),
        ensures
            one == other,
    {
    }
}
