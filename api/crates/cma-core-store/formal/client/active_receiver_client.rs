use cma_core_store::work_schema::active_receiver::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn a_row_belongs_to_its_own_shard(stored: i64, expected: u16) {
        let current = row_shard_is_current(Some(stored), expected);
        let missing = row_shard_is_current(None, expected);
        assert(!missing && (current <==> stored == expected)); // checks row_shard_rule as active-receiver-shard with active_receiver_client::a_row_belongs_to_its_own_shard in active_receiver::receiver_rules_qualify_members_epochs_and_grants
    }

    pub fn an_epoch_is_read_or_refused(value: i64) {
        let absent = observed_epoch(StoredEpoch::Absent);
        let stored = observed_epoch(StoredEpoch::Integer(value));
        let malformed = observed_epoch(StoredEpoch::Malformed);
        assert(absent == ObservedEpoch::Known(0) && malformed is Malformed && (value < 0 ==> stored is Negative) && (value == 7 ==> stored == ObservedEpoch::Known(7))); // checks stored_epoch_rule as active-receiver-epoch with active_receiver_client::an_epoch_is_read_or_refused in active_receiver::receiver_rules_qualify_members_epochs_and_grants
    }

    pub fn only_a_started_runtime_of_the_owner_qualifies(member: &str, runtime: &str, boot: &str, generation: u64) {
        let started = ReceiverRuntime { runtime, generation: Some(generation), boot: Some(boot) };
        let evidence = ReceiverEvidence { status: SandboxStatus::Active, protocol: 2, current_protocol: 2, member, shard_is_owned: true, runtime: Some(started) };
        let granted = receiver_generation(evidence);
        let inactive = receiver_generation(ReceiverEvidence { status: SandboxStatus::Paused, ..evidence });
        let outdated = receiver_generation(ReceiverEvidence { protocol: 1, ..evidence });
        let foreign = receiver_generation(ReceiverEvidence { shard_is_owned: false, ..evidence });
        let unstarted = receiver_generation(ReceiverEvidence { runtime: None, ..evidence });
        let unbooted = receiver_generation(ReceiverEvidence { runtime: Some(ReceiverRuntime { boot: None, ..started }), ..evidence });
        assert(inactive is None && outdated is None && foreign is None && unstarted is None && unbooted is None && (granted is Some <==> member@.len() > 0 && runtime@.len() > 0 && boot@.len() > 0 && generation > 0) && (granted is Some ==> granted == Some(generation))); // checks receiver_generation_rule as active-receiver-generation with active_receiver_client::only_a_started_runtime_of_the_owner_qualifies in active_receiver::receiver_rules_qualify_members_epochs_and_grants
    }

    pub fn an_operation_brings_its_own_fence(fence: u64) {
        let numbered = receiver_fence(Some(fence), 1);
        let unnumbered = receiver_fence(None, 1);
        assert(numbered == fence && unnumbered == 1); // checks receiver_fence_rule as active-receiver-fence with active_receiver_client::an_operation_brings_its_own_fence in active_receiver::receiver_rules_qualify_members_epochs_and_grants
    }

    pub fn only_a_delivery_is_bound_to_a_due_revision() {
        let delivery = requires_due_delivery(ActiveReceiverPurpose::CredentialDelivery);
        let workspace = requires_due_delivery(ActiveReceiverPurpose::Workspace);
        assert(delivery && !workspace); // checks due_delivery_rule as active-receiver-purpose with active_receiver_client::only_a_delivery_is_bound_to_a_due_revision in active_receiver::receiver_rules_qualify_members_epochs_and_grants
    }

    pub fn a_grant_is_renewed_in_its_second_half() {
        let early = grant_is_fresh(3_501, 2_000, 3_000);
        let half = grant_is_fresh(3_500, 2_000, 3_000);
        assert(early && !half); // checks grant_is_fresh_rule as active-receiver-term with active_receiver_client::a_grant_is_renewed_in_its_second_half in active_receiver::receiver_rules_qualify_members_epochs_and_grants
    }

    pub fn a_reservation_takes_the_next_epoch() {
        let first = next_receiver_epoch(0);
        let last = next_receiver_epoch(u64::MAX);
        assert(first == Some(1u64) && last is None); // checks next_epoch_rule as active-receiver-next with active_receiver_client::a_reservation_takes_the_next_epoch in active_receiver::receiver_rules_qualify_members_epochs_and_grants
    }
}
