use cma_core_store::work_claim_authority::rules::StoredValue;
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

    pub fn a_live_or_malformed_receiver_is_not_replaced() {
        let plan = takeover_plan();
        proof { reveal_strlit("missing"); reveal_strlit("null"); reveal_strlit("object"); reveal_strlit("string"); }
        assert("object"@ != "missing"@ && "object"@ != "null"@) by { assert("object"@.len() == 6 && "missing"@.len() == 7 && "null"@.len() == 4); }
        assert("string"@ != "missing"@ && "string"@ != "null"@ && "string"@ != "object"@) by { assert("string"@.len() == 6 && "missing"@.len() == 7 && "null"@.len() == 4 && "string"@[0] == 's' && "object"@[0] == 'o'); }
        let ghost live = StoredReceiver { bson_type: "object"@, member_is_text: true, epoch_is_integer: true, expires_at: Some(8int), same_runtime: true };
        assert(!receiver_replaced(plan, live, 7) && receiver_replaced(plan, live, 8) && receiver_replaced(plan, StoredReceiver { same_runtime: false, ..live }, 7) && !receiver_replaced(plan, StoredReceiver { expires_at: None, same_runtime: false, ..live }, 7) && !receiver_replaced(plan, StoredReceiver { epoch_is_integer: false, ..live }, 8) && !receiver_replaced(plan, StoredReceiver { bson_type: "string"@, ..live }, 8) && receiver_replaced(plan, StoredReceiver { bson_type: "missing"@, ..live }, 7)); // checks takeover_rule as active-receiver-takeover with active_receiver_client::a_live_or_malformed_receiver_is_not_replaced in active_receiver::takeover_and_due_delivery_keep_their_exact_documents
    }

    pub fn a_delivery_needs_a_reason_and_no_running_maintenance() {
        let plan = delivery_plan(100, 10);
        proof { reveal_strlit("managed"); reveal_strlit("managed_connection"); reveal_strlit("api_key"); }
        assert("api_key"@ != "managed"@ && "api_key"@ != "managed_connection"@) by { assert("api_key"@[0] == 'a' && "managed"@[0] == 'm' && "managed_connection"@[0] == 'm'); }
        let ghost calm = StoredDelivery { pending: false, source: StoredValue::Missing, debts: 0, issued_at: Some(901int), expires_at: Some(1_011int), generation_floor: StoredValue::Missing, grant_floor: StoredValue::Null, generation: StoredValue::Integer(1), maintenance_until: StoredValue::Missing };
        assert(!delivery_due(plan, calm, 1_000) && delivery_due(plan, StoredDelivery { issued_at: Some(900int), ..calm }, 1_000) && delivery_due(plan, StoredDelivery { expires_at: Some(1_010int), ..calm }, 1_000) && delivery_due(plan, StoredDelivery { debts: 1, ..calm }, 1_000) && delivery_due(plan, StoredDelivery { grant_floor: StoredValue::Integer(1), ..calm }, 1_000) && !delivery_due(plan, StoredDelivery { debts: 1, source: StoredValue::Text("api_key"@), ..calm }, 1_000) && delivery_due(plan, StoredDelivery { pending: true, source: StoredValue::Text("api_key"@), ..calm }, 1_000) && !delivery_due(plan, StoredDelivery { pending: true, maintenance_until: StoredValue::Integer(1_001), ..calm }, 1_000) && !delivery_due(plan, StoredDelivery { pending: true, maintenance_until: StoredValue::Text("api_key"@), ..calm }, 1_000) && !delivery_due(plan, StoredDelivery { debts: 1, source: StoredValue::Integer(1), ..calm }, 1_000) && delivery_due(plan, StoredDelivery { debts: 1, source: StoredValue::Undefined, ..calm }, 1_000) && delivery_due(plan, StoredDelivery { debts: 1, maintenance_until: StoredValue::Undefined, ..calm }, 1_000) && !delivery_due(plan, StoredDelivery { debts: 1, source: StoredValue::Other(4), ..calm }, 1_000)); // checks delivery_rule as active-receiver-delivery with active_receiver_client::a_delivery_needs_a_reason_and_no_running_maintenance in active_receiver::takeover_and_due_delivery_keep_their_exact_documents
    }
    pub fn a_held_renewal_waits_for_its_retry_time() {
        let reasons = renewal_reasons();
        let ghost held = StoredRenewal { retry_at: StoredValue::Integer(8), held_generation: StoredValue::Integer(2), generation: StoredValue::WholeNumber(2), held_floor: StoredValue::Integer(0), generation_floor: StoredValue::Missing, grant_floor: StoredValue::Null };
        assert(!renewal_is_due(reasons, held, 7) && renewal_is_due(reasons, held, 8) && renewal_is_due(reasons, StoredRenewal { generation: StoredValue::Integer(3), ..held }, 7) && renewal_is_due(reasons, StoredRenewal { grant_floor: StoredValue::Integer(1), ..held }, 7) && !renewal_is_due(reasons, StoredRenewal { generation_floor: StoredValue::Integer(0), grant_floor: StoredValue::Integer(1), ..held }, 7) && renewal_is_due(reasons, StoredRenewal { retry_at: StoredValue::Missing, ..held }, 0)); // checks renewal_rule as active-receiver-renewal with active_receiver_client::a_held_renewal_waits_for_its_retry_time in active_receiver::takeover_and_due_delivery_keep_their_exact_documents
    }

    pub fn terminated_owner_read_error_cannot_be_absent() {
        let mut owners = Vec::<u64>::new();
        owners.push(7);
        owners.push(13);
        owners.push(7);
        let added = terminated_owner_roster::<u64, u64>(Ok(owners));
        let empty = terminated_owner_roster::<u64, u64>(Ok(Vec::new()));
        let malformed = terminated_owner_roster::<u64, u64>(Err(19));
        let unavailable = terminated_owner_roster::<u64, u64>(Err(23));
        assert((added matches Ok(Some(selected)) && selected@ == seq![7u64,13u64,7u64]) && empty == Ok(None) && malformed == Err(19) && unavailable == Err(23)); // checks terminated_owner_roster_result with active_receiver_client::terminated_owner_read_error_cannot_be_absent in active_receiver::due_operations_require_a_readable_terminated_owner_roster
    }
}
