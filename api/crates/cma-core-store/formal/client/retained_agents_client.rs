use cma_core_store::sandbox_transactions::retained_agents::rules::{
    admission_publication, agent_is_unchanged, agent_write_applied, attachment_change, attachment_miss, attachment_write,
    child_was_fenced, leaseless_agent_is_owned, leaseless_agents, one_comparison, publication_may_start, publishes_after_scope,
    settled_lease, AgentPublicationKind, AttachmentChange, LeaselessAgents, SettledLease,
};
use cma_kit_mongo::guarded::{FenceCheck, PreemptionOutcome, TransitionOutcome};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {
    pub fn a_change_applies_only_to_the_agent_that_was_read<A, F: Copy + FnOnce(&A, &A) -> bool>(read: &A, changed: &A, same: F)
        requires
            same.requires((read, read)), one_comparison(same, read, read), same.ensures((read, read), true),
            same.requires((changed, read)), one_comparison(same, changed, read), same.ensures((changed, read), false),
    {
        let own = agent_is_unchanged(read, read, 4, 4, same);
        let older = agent_is_unchanged(read, read, 3, 4, same);
        let other = agent_is_unchanged(changed, read, 4, 4, same);
        assert(own && !older && !other); // checks agent_unchanged_rule with retained_agents_client::a_change_applies_only_to_the_agent_that_was_read in retained_agents::a_change_applies_only_to_the_agent_that_was_read
    }

    pub fn only_an_admission_starts_without_a_fence() {
        let pause = publication_may_start(AgentPublicationKind::PauseAdmission, None);
        let update = publication_may_start(AgentPublicationKind::UpdateAdmission, Some(0));
        let restored = publication_may_start(AgentPublicationKind::PauseCancellation, None);
        let revived = publication_may_start(AgentPublicationKind::Revive, Some(0));
        let targeted = publication_may_start(AgentPublicationKind::UpdateTarget, Some(-1));
        let fenced = publication_may_start(AgentPublicationKind::UpdateRollback, Some(1));
        assert(pause && update && !restored && !revived && !targeted && fenced); // checks publication_start_rule with retained_agents_client::only_an_admission_starts_without_a_fence in retained_agents::only_an_admission_starts_without_a_fence
    }

    pub fn only_a_pause_and_an_update_park_agents() {
        let paused = admission_publication(MajorOpKind::PauseSandbox);
        let updated = admission_publication(MajorOpKind::UpdateSandboxImage);
        let revived = admission_publication(MajorOpKind::ReviveSandbox);
        let created = admission_publication(MajorOpKind::ProvisionSandbox);
        assert(paused == Some(AgentPublicationKind::PauseAdmission) && updated == Some(AgentPublicationKind::UpdateAdmission) && revived is None && created is None); // checks admission_publication_rule with retained_agents_client::only_a_pause_and_an_update_park_agents in retained_agents::only_a_pause_and_an_update_park_agents
    }

    pub fn a_publication_decides_the_attachment<A: Copy>(attachment: A) {
        let silent = attachment_change(None::<Option<A>>);
        let named = attachment_change(Some(Some(attachment)));
        let ended = attachment_change(Some(None::<A>));
        assert(silent is Keep && named == AttachmentChange::Set(attachment) && ended is Clear); // checks attachment_change_rule with retained_agents_client::a_publication_decides_the_attachment in retained_agents::a_publication_decides_the_attachment
    }

    pub fn a_settlement_is_bound_to_the_lease_that_was_read<M, L: Copy>(marker: &M, lease: L) {
        let open = settled_lease(None::<&M>, Some(lease));
        let exact = settled_lease(Some(marker), Some(lease));
        let missing = settled_lease(Some(marker), None::<L>);
        assert(open is Open && exact == SettledLease::Exact(lease) && missing is Missing); // checks settled_lease_rule with retained_agents_client::a_settlement_is_bound_to_the_lease_that_was_read in retained_agents::a_settlement_is_bound_to_the_lease_that_was_read
    }

    pub fn segments_are_published_in_the_scope<F: Copy>(segments: F) {
        let before = publishes_after_scope(Some(segments));
        let after = publishes_after_scope(None::<F>);
        assert(!before && after); // checks publication_order_rule with retained_agents_client::segments_are_published_in_the_scope in retained_agents::segments_are_published_in_the_scope
    }

    pub fn a_child_is_fenced_only_at_its_planned_fence() {
        let own = child_was_fenced(PreemptionOutcome::Applied { fence: 7 }, 7);
        let newer = child_was_fenced(PreemptionOutcome::Applied { fence: 8 }, 7);
        let stale = child_was_fenced(PreemptionOutcome::StaleFence, 7);
        let gone = child_was_fenced(PreemptionOutcome::Superseded, 7);
        assert(own && !newer && !stale && !gone); // checks child_fenced_rule with retained_agents_client::a_child_is_fenced_only_at_its_planned_fence in retained_agents::a_child_is_fenced_only_at_its_planned_fence
    }

    pub fn only_an_applied_write_goes_on() {
        let applied = agent_write_applied(TransitionOutcome::Applied);
        let stale = agent_write_applied(TransitionOutcome::StaleFence);
        let gone = agent_write_applied(TransitionOutcome::Superseded);
        assert(applied && !stale && !gone); // checks agent_write_rule with retained_agents_client::only_an_applied_write_goes_on in retained_agents::only_an_applied_write_goes_on
    }

    pub fn exactly_one_agent_loses_its_attachment() {
        let one = attachment_write(1);
        let none = attachment_write(0);
        let two = attachment_write(2);
        assert(one == Some(TransitionOutcome::Applied) && none is None && two is None); // checks attachment_write_rule with retained_agents_client::exactly_one_agent_loses_its_attachment in retained_agents::exactly_one_agent_loses_its_attachment
    }

    pub fn a_missed_write_names_its_fence() {
        let stale = attachment_miss(FenceCheck::StaleFence);
        let current = attachment_miss(FenceCheck::Current);
        let gone = attachment_miss(FenceCheck::Superseded);
        assert(stale is StaleFence && current is Superseded && gone is Superseded); // checks attachment_miss_rule with retained_agents_client::a_missed_write_names_its_fence in retained_agents::a_missed_write_names_its_fence
    }

    pub fn an_agent_without_a_lease_belongs_to_the_owner(owner: &str, other: &str)
        requires other@ != owner@,
    {
        let own = leaseless_agent_is_owned(Some(owner), owner);
        let foreign = leaseless_agent_is_owned(Some(other), owner);
        let unnamed = leaseless_agent_is_owned(None, owner);
        assert(own && !foreign && !unnamed); // checks leaseless_owner_rule with retained_agents_client::an_agent_without_a_lease_belongs_to_the_owner in retained_agents::an_agent_without_a_lease_belongs_to_the_owner
    }

    pub fn too_many_agents_are_refused_as_a_whole() {
        let none = leaseless_agents(0, 2);
        let full = leaseless_agents(2, 2);
        let over = leaseless_agents(3, 2);
        let nothing = leaseless_agents(0, 0);
        assert(none is Empty && full is Fence && over is TooMany && nothing is Empty); // checks leaseless_agents_rule with retained_agents_client::too_many_agents_are_refused_as_a_whole in retained_agents::too_many_agents_are_refused_as_a_whole
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::retained_agents::rules::*;

    /// The same inputs have one answer.
    proof fn agent_is_unchanged_has_one_answer<A, Call4: FnOnce(&A, &A) -> bool>(
        stored: &A, read: &A, expected_revision: u64, revision: u64, same: Call4, one: bool, other: bool,
    )
        requires
            same.requires((stored, read)) && one_comparison(same, stored, read),
            agent_unchanged_rule(stored, read, expected_revision, revision, same, one),
            agent_unchanged_rule(stored, read, expected_revision, revision, same, other),
        ensures
            one == other,
    {
    }
}
