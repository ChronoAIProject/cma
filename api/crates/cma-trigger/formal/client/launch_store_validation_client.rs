use cma_trigger::launch_store_validation_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_durable_admission(trigger: &str, public: &str, revision: &str) {
    let a = LaunchAdmissionIdentity { trigger, public, revision };
    let b = LaunchAdmissionIdentity { trigger, public, revision };
    let event = LaunchAdmissionFirstEvent::Other;
    let raised = check_launch_admission(true, a, b, false, false, 0, 2, event);
    assert(raised == Err(LaunchAdmissionRefusal::Corrupt("new Launch has a nonzero event head"))); // checks launch_admission_check_result with check_durable_admission in durable_admission_preserves_refusal_priority
    let a = LaunchAdmissionIdentity { trigger, public, revision };
    let b = LaunchAdmissionIdentity { trigger, public, revision };
    let accepted = check_launch_admission(true, a, b, false, false, 0, 0, LaunchAdmissionFirstEvent::Created);
    assert(accepted == Ok(()));
}

pub fn check_durable_ready_observation(revision: u64) {
    let rejected = ready_observation_lease(true, true, 5, 4, 0, Some(42u8));
    assert(rejected is None); // checks ready_observation_check_result with check_durable_ready_observation in durable_store_rejects_foreign_ready_work
    let accepted = ready_observation_lease(true, true, revision, revision, 0, Some(42u8));
    assert(accepted == Some(42));
}

pub fn check_durable_event_sequence() {
    let next = next_launch_event(6);
    assert(next == Some(7)); // checks next_launch_event_result with check_durable_event_sequence in durable_events_preserve_order_and_partial_overflow_progress
    let overflow = next_launch_event(u64::MAX);
    assert(overflow is None);
}

pub fn check_durable_handoff_binding() {
    let a = HandoffIdentity { id: "handoff", owner: "owner", launch: "launch", service: "github", intent: "intent", provider_id: "provider" };
    let b = HandoffIdentity { id: "handoff", owner: "owner", launch: "launch", service: "drive", intent: "intent", provider_id: "provider" };
    assert("github"@ != "drive"@) by(compute);
    let changed = same_handoff_identity(a, b);
    assert(!changed); // checks same_handoff_identity_result with check_durable_handoff_binding in durable_handoff_updates_reject_changed_binding
    let a = HandoffIdentity { id: "handoff", owner: "owner", launch: "launch", service: "github", intent: "intent", provider_id: "provider" };
    let b = HandoffIdentity { id: "handoff", owner: "owner", launch: "launch", service: "github", intent: "intent", provider_id: "provider" };
    let exact = same_handoff_identity(a, b);
    assert(exact);
}

fn stored_launch(owner: &str) -> (launch: ImmutableLaunchFields<'_>)
    ensures
        launch.id@ == "launch"@, launch.identity.trigger@ == "trigger"@, launch.identity.public@ == "public"@,
        launch.identity.revision@ == "revision"@, launch.owner@ == owner@, !launch.creator_authority,
        launch.placement is None, launch.referrer is None, launch.input_binding is None,
        launch.key@ == "key"@, launch.fingerprint@ == "fingerprint"@, launch.created_at@ == "at"@, launch.event_head == 1,
{
    ImmutableLaunchFields {
        id: "launch", identity: LaunchAdmissionIdentity { trigger: "trigger", public: "public", revision: "revision" },
        owner, creator_authority: false, placement: None, referrer: None, input_binding: None,
        key: "key", fingerprint: "fingerprint", created_at: "at", event_head: 1,
    }
}

pub fn check_durable_immutable_launch() {
    assert("owner"@ != "other-owner"@) by(compute);
    let changed = same_immutable_launch_fields(stored_launch("owner"), stored_launch("other-owner"));
    assert(!changed); // checks same_immutable_launch_fields_result with check_durable_immutable_launch in durable_updates_preserve_immutable_owner_and_confirmations
    let exact = same_immutable_launch_fields(stored_launch("owner"), stored_launch("owner"));
    assert(exact);
}
}
