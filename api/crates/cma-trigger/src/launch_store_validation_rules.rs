//! Plain-data decisions for durable Launch persistence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_store_validation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchAdmissionIdentity<'a> {
    pub trigger: &'a str,
    pub public: &'a str,
    pub revision: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LaunchAdmissionFirstEvent {
    Created,
    Other,
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchAdmissionRefusal {
    Retired,
    Unavailable,
    Corrupt(&'static str),
}

// Rule — Check publication, the exact frozen identity, review, and then the
// event origin. Report the earliest refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_admission_check_result(published, launch, trigger, requires_review, started, confirmation_count, head, event, r)))]
#[allow(
    clippy::too_many_arguments,
    reason = "Each argument is one independent admission fact"
)]
pub fn check_launch_admission(
    published: bool,
    launch: LaunchAdmissionIdentity<'_>,
    trigger: LaunchAdmissionIdentity<'_>,
    requires_review: bool,
    started: bool,
    confirmation_count: usize,
    head: u64,
    event: LaunchAdmissionFirstEvent,
) -> Result<(), LaunchAdmissionRefusal> {
    if !published {
        return Err(LaunchAdmissionRefusal::Retired);
    }
    if launch.trigger != trigger.trigger
        || launch.public != trigger.public
        || launch.revision != trigger.revision
    {
        return Err(LaunchAdmissionRefusal::Unavailable);
    }
    if requires_review && !started && confirmation_count != 0 {
        return Err(LaunchAdmissionRefusal::Corrupt(
            "publisher-required review cannot be preconfirmed",
        ));
    }
    if head != 0 {
        return Err(LaunchAdmissionRefusal::Corrupt(
            "new Launch has a nonzero event head",
        ));
    }
    if !matches!(event, LaunchAdmissionFirstEvent::Created) {
        return Err(LaunchAdmissionRefusal::Corrupt(
            "Launch admission omitted its Created event",
        ));
    }
    Ok(())
}

// Rule — A ready observation must use the finishing state and current
// revision, bring no events, and have a work lease to replay.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures ready_observation_check_result(ready, finishing, revision, expected, events, lease, r)))]
pub fn ready_observation_lease<T>(
    ready: bool,
    finishing: bool,
    revision: u64,
    expected: u64,
    events: usize,
    lease: Option<T>,
) -> Option<T> {
    if ready && finishing && revision == expected && events == 0 {
        lease
    } else {
        None
    }
}

// Rule — Event numbering appends exactly one sequence number or refuses overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures next_launch_event_result(head, r)))]
pub fn next_launch_event(head: u64) -> Option<u64> {
    head.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HandoffIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub launch: &'a str,
    pub service: &'a str,
    pub intent: &'a str,
    pub provider_id: &'a str,
}

// Rule — A stored handoff can change state or timing only under the original identity.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures same_handoff_identity_result(current, changed, r)))]
pub fn same_handoff_identity(current: HandoffIdentity<'_>, changed: HandoffIdentity<'_>) -> bool {
    current.id == changed.id
        && current.owner == changed.owner
        && current.launch == changed.launch
        && current.service == changed.service
        && current.intent == changed.intent
        && current.provider_id == changed.provider_id
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImmutableLaunchFields<'a> {
    pub id: &'a str,
    pub identity: LaunchAdmissionIdentity<'a>,
    pub owner: &'a str,
    pub creator_authority: bool,
    pub placement: Option<&'a str>,
    pub referrer: Option<&'a str>,
    pub input_binding: Option<&'a str>,
    pub key: &'a str,
    pub fingerprint: &'a str,
    pub created_at: &'a str,
    pub event_head: u64,
}

// Rule — A Launch replacement preserves identity, owner, authority, optional
// placement, origin and binding, command keys, creation date and event cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures same_immutable_launch_fields_result(current, changed, r)))]
pub fn same_immutable_launch_fields(
    current: ImmutableLaunchFields<'_>,
    changed: ImmutableLaunchFields<'_>,
) -> bool {
    current.id == changed.id
        && current.identity.trigger == changed.identity.trigger
        && current.identity.public == changed.identity.public
        && current.identity.revision == changed.identity.revision
        && current.owner == changed.owner
        && current.creator_authority == changed.creator_authority
        && current.placement == changed.placement
        && current.referrer == changed.referrer
        && current.input_binding == changed.input_binding
        && current.key == changed.key
        && current.fingerprint == changed.fingerprint
        && current.created_at == changed.created_at
        && current.event_head == changed.event_head
}
