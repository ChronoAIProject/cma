use cma_core_store::sandbox_transactions::revive_publication::rules::{
    attached_generation, attachment_is_proved, attachment_matches_status, credential_is_published, credential_renewal,
    is_first_attachment, next_conversation_generation, one_comparison, one_judgement, owner_stop_evidence, parked_before_revive,
    pinned_image, planned_revive_matches, revive_predecessor, revive_publishes, revived_agent_is_own, AnsweredAgent,
    CredentialRenewal, Predecessor, PublishedCredential, ReopenedAgent, StoredCredential,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn a_retried_revive_keeps_its_parking_operation() {
        let paused = revive_predecessor(SandboxStatus::Paused, Some((MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback)));
        let ended = revive_predecessor(SandboxStatus::Paused, Some((MajorOpKind::ReviveSandbox, OpExecPhase::Executing)));
        let retried = revive_predecessor(SandboxStatus::Paused, Some((MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback)));
        let active = revive_predecessor(SandboxStatus::Active, Some((MajorOpKind::PauseSandbox, OpExecPhase::Executing)));
        let created = revive_predecessor(SandboxStatus::Paused, Some((MajorOpKind::ProvisionSandbox, OpExecPhase::Executing)));
        let bare = revive_predecessor(SandboxStatus::Paused, None);
        assert(paused is Current && ended is Current && retried is Stored && active is Nothing && created is Nothing && bare is Nothing); // checks revive_predecessor_rule with revive_publication_client::a_retried_revive_keeps_its_parking_operation in revive_publication::a_retried_revive_keeps_its_parking_operation
    }

    pub fn only_an_earlier_pause_or_update_parked_the_agents() {
        let paused = parked_before_revive(MajorOpKind::PauseSandbox, 4, 5);
        let updated = parked_before_revive(MajorOpKind::UpdateSandboxImage, 4, 5);
        let same = parked_before_revive(MajorOpKind::PauseSandbox, 5, 5);
        let revived = parked_before_revive(MajorOpKind::ReviveSandbox, 4, 5);
        assert(paused && updated && !same && !revived); // checks parking_operation_rule with revive_publication_client::only_an_earlier_pause_or_update_parked_the_agents in revive_publication::only_an_earlier_pause_or_update_parked_the_agents
    }

    pub fn a_revive_keeps_only_an_immutable_image<F: Copy + FnOnce(&str) -> bool>(pinned: &str, moving: &str, immutable: F)
        requires
            immutable.requires((pinned,)), one_judgement(immutable, pinned), immutable.ensures((pinned,), true),
            immutable.requires((moving,)), one_judgement(immutable, moving), immutable.ensures((moving,), false),
    {
        let kept = pinned_image(Some(pinned), immutable);
        let refused = pinned_image(Some(moving), immutable);
        let missing = pinned_image(None, |image: &str| -> bool requires false { true });
        assert(kept == Some(pinned) && refused is None && missing is None); // checks pinned_image_rule with revive_publication_client::a_revive_keeps_only_an_immutable_image in revive_publication::a_revive_keeps_only_an_immutable_image
    }

    pub fn only_a_managed_credential_is_renewed() {
        let supplied = credential_renewal(false, None, -1, true);
        let usable = credential_renewal(true, Some(11), 10_999, false);
        let ending = credential_renewal(true, Some(10), 10_999, false);
        let missing = credential_renewal(true, None, 10_999, false);
        let narrow = credential_renewal(true, Some(11), 10_999, true);
        let past = credential_renewal(true, Some(11), -1, false);
        assert(supplied is Keep && usable is Keep && ending is Renew && missing is Renew && narrow is Renew && past is Refuse); // checks credential_renewal_rule with revive_publication_client::only_a_managed_credential_is_renewed in revive_publication::only_a_managed_credential_is_renewed
    }

    pub fn only_the_requested_plan_is_staged<S, F: Copy + FnOnce(&S, &S) -> bool>(own: &S, other: &S, same: F)
        requires
            same.requires((own, own)), one_comparison(same, own, own), same.ensures((own, own), true),
            same.requires((other, own)), one_comparison(same, other, own), same.ensures((other, own), false),
    {
        let requested = planned_revive_matches(own, own, same);
        let changed = planned_revive_matches(other, own, same);
        assert(requested && !changed); // checks planned_revive_rule with revive_publication_client::only_the_requested_plan_is_staged in revive_publication::only_the_requested_plan_is_staged
    }

    pub fn only_an_executing_revive_is_published(agent: String, workspace: String) {
        let sandbox = OperationResource::Sandbox;
        let agent = OperationResource::Agent(agent);
        let workspace = OperationResource::Workspace(workspace);
        let own = revive_publishes(&sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
        let child = revive_publishes(&agent, MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
        let part = revive_publishes(&workspace, MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
        let pause = revive_publishes(&sandbox, MajorOpKind::PauseSandbox, OpExecPhase::Executing);
        let ending = revive_publishes(&sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback);
        assert(own && !child && !part && !pause && !ending); // checks revive_publishes_rule with revive_publication_client::only_an_executing_revive_is_published in revive_publication::only_an_executing_revive_is_published
    }

    pub fn an_agent_belongs_to_the_revived_sandbox(id: &str, owner: &str, other: &str)
        requires other@ != id@, other@ != owner@,
    {
        let own = revived_agent_is_own((id, owner), (id, owner));
        let elsewhere = revived_agent_is_own((other, owner), (id, owner));
        let sold = revived_agent_is_own((id, other), (id, owner));
        assert(own && !elsewhere && !sold); // checks revived_agent_rule with revive_publication_client::an_agent_belongs_to_the_revived_sandbox in revive_publication::an_agent_belongs_to_the_revived_sandbox
    }

    pub fn exactly_the_ready_agents_are_attached() {
        let ready = attachment_matches_status(true, AgentStatus::Ready);
        let detached = attachment_matches_status(false, AgentStatus::Ready);
        let failed = attachment_matches_status(false, AgentStatus::Failed);
        let kept = attachment_matches_status(true, AgentStatus::Failed);
        assert(ready && !detached && failed && !kept); // checks attachment_status_rule with revive_publication_client::exactly_the_ready_agents_are_attached in revive_publication::exactly_the_ready_agents_are_attached
    }

    pub fn an_owner_stop_needs_its_whole_evidence<S: Copy, L: Copy, P: Copy>(slots: S, lease: L, proof: P) {
        let whole = owner_stop_evidence(Some(slots), Some(lease), Some(proof));
        let closed = owner_stop_evidence(None::<S>, Some(lease), Some(proof));
        let orphan = owner_stop_evidence(Some(slots), None::<L>, Some(proof));
        let unproved = owner_stop_evidence(Some(slots), Some(lease), None::<P>);
        assert(whole == Some((slots, lease, proof)) && closed is None && orphan is None && unproved is None); // checks owner_stop_rule with revive_publication_client::an_owner_stop_needs_its_whole_evidence in revive_publication::an_owner_stop_needs_its_whole_evidence
    }

    pub fn only_the_credential_in_custody_is_published<S, A, F: Copy + FnOnce(&S, &S) -> bool, G: Copy + Fn(&A, &A) -> bool>(
        id: &str, owner: &str, other: &str, source: &S, foreign: &S, authority: &A, older: &A, same_source: F, same_authority: G,
    )
        requires
            other@ != id@, other@ != owner@,
            same_source.requires((source, source)), one_comparison(same_source, source, source), same_source.ensures((source, source), true),
            same_source.requires((foreign, source)), one_comparison(same_source, foreign, source), same_source.ensures((foreign, source), false),
            same_authority.requires((authority, authority)), one_comparison(same_authority, authority, authority), same_authority.ensures((authority, authority), true),
            same_authority.requires((older, authority)), one_comparison(same_authority, older, authority), same_authority.ensures((older, authority), false),
    {
        let held = StoredCredential { sandbox_id: id, owner, source, authority, source_is_valid: true, connection_matches: true };
        let named = PublishedCredential { sandbox_id: id, owner, source, authority, current: Some(authority) };
        let own = credential_is_published(&held, &named, same_source, same_authority);
        let elsewhere = credential_is_published(&StoredCredential { sandbox_id: other, ..held }, &named, same_source, same_authority);
        let sold = credential_is_published(&StoredCredential { owner: other, ..held }, &named, same_source, same_authority);
        let supplied = credential_is_published(&StoredCredential { source: foreign, ..held }, &named, same_source, same_authority);
        let stale = credential_is_published(&StoredCredential { authority: older, ..held }, &named, same_source, same_authority);
        let broken = credential_is_published(&StoredCredential { source_is_valid: false, ..held }, &named, same_source, same_authority);
        let rerouted = credential_is_published(&StoredCredential { connection_matches: false, ..held }, &named, same_source, same_authority);
        let unnamed = credential_is_published(&held, &PublishedCredential { current: None, ..named }, same_source, same_authority);
        let previous = credential_is_published(&held, &PublishedCredential { current: Some(older), ..named }, same_source, same_authority);
        assert(own && !elsewhere && !sold && !supplied && !stale && !broken && !rerouted && !unnamed && !previous); // checks published_credential_rule with revive_publication_client::only_the_credential_in_custody_is_published in revive_publication::only_the_credential_in_custody_is_published
    }

    pub fn a_receiver_needs_a_positive_generation() {
        let bound = attached_generation(Some(3));
        let zero = attached_generation(Some(0));
        let missing = attached_generation(None);
        assert(bound == Some(3u64) && zero is None && missing is None); // checks attached_generation_rule with revive_publication_client::a_receiver_needs_a_positive_generation in revive_publication::a_receiver_needs_a_positive_generation
    }

    pub fn a_conversation_never_falls_behind_its_runtime() {
        let next = next_conversation_generation(Some(4), 3);
        let raised = next_conversation_generation(Some(4), 9);
        let zero = next_conversation_generation(Some(0), 3);
        let last = next_conversation_generation(Some(u64::MAX), 3);
        let missing = next_conversation_generation(None, 3);
        assert(next == Some(5u64) && raised == Some(9u64) && zero is None && last is None && missing is None); // checks conversation_generation_rule with revive_publication_client::a_conversation_never_falls_behind_its_runtime in revive_publication::a_conversation_never_falls_behind_its_runtime
    }

    pub fn a_receiver_is_attached_only_with_its_whole_proof(agent: &str, runtime: &str, boot: &str, operation: &str, conversation: &str, other: &str)
        requires
            operation@ != ""@, other@ != agent@, other@ != runtime@, other@ != boot@, other@ != conversation@,
    {
        let answer = AnsweredAgent { agent, runtime, boot, fence: 1, operation, conversation };
        let stored = ReopenedAgent { agent, status: AgentStatus::Ready, conversation: Some(conversation), conversation_generation: Some(5), runtime, boot: Some(boot) };
        let own = attachment_is_proved(answer, stored, 5);
        let failed = attachment_is_proved(answer, ReopenedAgent { status: AgentStatus::Failed, ..stored }, 5);
        let elsewhere = attachment_is_proved(AnsweredAgent { agent: other, ..answer }, stored, 5);
        let moved = attachment_is_proved(AnsweredAgent { runtime: other, ..answer }, stored, 5);
        let rebooted = attachment_is_proved(AnsweredAgent { boot: other, ..answer }, stored, 5);
        let unfenced = attachment_is_proved(AnsweredAgent { fence: 0, ..answer }, stored, 5);
        let unnamed = attachment_is_proved(AnsweredAgent { operation: "", ..answer }, stored, 5);
        let foreign = attachment_is_proved(AnsweredAgent { conversation: other, ..answer }, stored, 5);
        let late = attachment_is_proved(answer, stored, 6);
        assert(own && !failed && !elsewhere && !moved && !rebooted && !unfenced && !unnamed && !foreign && !late); // checks attachment_proof_rule with revive_publication_client::a_receiver_is_attached_only_with_its_whole_proof in revive_publication::a_receiver_is_attached_only_with_its_whole_proof
    }

    pub fn an_agent_is_attached_once<T>(earlier: T) {
        let first = is_first_attachment(None::<T>);
        let second = is_first_attachment(Some(earlier));
        assert(first && !second); // checks single_attachment_rule with revive_publication_client::an_agent_is_attached_once in revive_publication::an_agent_is_attached_once
    }
}
