use cma_notifications::triggers::*;
use vstd::prelude::*;

verus! {

pub fn check_automatic_notice() {
    let manual = plan_automatic_notice(AutomaticTrigger::SandboxPaused {
        sandbox: "s1", operation: "p3", origin: PauseOrigin::Manual,
    });
    let inactivity = plan_automatic_notice(AutomaticTrigger::SandboxPaused {
        sandbox: "s1", operation: "p3", origin: PauseOrigin::Inactivity,
    });
    let credit = plan_automatic_notice(AutomaticTrigger::SandboxPaused {
        sandbox: "s1", operation: "p3", origin: PauseOrigin::Credit,
    });
    let reminder = plan_automatic_notice(AutomaticTrigger::PauseReminder {
        sandbox: "s1", cycle: 3, number: ReminderNumber::Second,
    });
    let approval = plan_automatic_notice(AutomaticTrigger::AgentApproval { agent: "a1", request: "r1" });
    let update = plan_automatic_notice(AutomaticTrigger::RuntimeUpdateFailed {
        sandbox: "s1", operation: "u1",
    });
    let exhausted = plan_automatic_notice(AutomaticTrigger::CreditUsedUp { issuer: "issuer", service: "cma", episode: "e1" });
    let ghost paused = AutomaticNotice {
        cause: AutomaticCause::Pause { sandbox: "s1", operation: "p3" },
        destination: AutomaticDestination::Sandbox("s1"), kind: AutomaticKind::SandboxPaused, action: AutomaticAction::Resume,
    };
    let ghost timely = AutomaticNotice {
        cause: AutomaticCause::Reminder { sandbox: "s1", cycle: 3, number: ReminderNumber::Second },
        destination: AutomaticDestination::Sandbox("s1"), kind: AutomaticKind::SecondReminder, action: AutomaticAction::Resume,
    };
    let ghost review = AutomaticNotice {
        cause: AutomaticCause::Approval { agent: "a1", request: "r1" },
        destination: AutomaticDestination::Agent("a1"), kind: AutomaticKind::AgentApprovalNeeded, action: AutomaticAction::ReviewApproval,
    };
    let ghost failure = AutomaticNotice {
        cause: AutomaticCause::RuntimeUpdate { sandbox: "s1", operation: "u1" },
        destination: AutomaticDestination::Sandbox("s1"), kind: AutomaticKind::RuntimeUpdateFailed,
        action: AutomaticAction::ReviewFailedUpdate,
    };
    let ghost funding = AutomaticNotice {
        cause: AutomaticCause::ExhaustedCredit { issuer: "issuer", service: "cma", episode: "e1" },
        destination: AutomaticDestination::Usage, kind: AutomaticKind::CreditUsedUp, action: AutomaticAction::AddCredit,
    };
    assert(manual is None && inactivity == Some(paused) && credit == Some(AutomaticNotice { action: AutomaticAction::AddCredit, ..paused }) && reminder == Some(timely) && approval == Some(review) && update == Some(failure) && exhausted == Some(funding)); // checks automatic_notice_result with automatic_triggers::check_automatic_notice in automatic_notices_preserve_the_cause_and_destination
}

pub fn check_automatic_recipient(edge: &str)
    requires vstd::utf8::encode_utf8(edge@).len() == 256,
{
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
        reveal_strlit("s1");
        reveal_strlit("p3");
        reveal_strlit("p2");
        reveal_strlit("1");
        assert(vstd::utf8::encode_utf8("owner"@).len() == 5) by(compute);
        assert(vstd::utf8::encode_utf8("s1"@).len() == 2) by(compute);
        assert(vstd::utf8::encode_utf8("p3"@).len() == 2) by(compute);
        assert(vstd::utf8::encode_utf8("1"@).len() == 1) by(compute);
    }
    let cause = AutomaticCause::Pause { sandbox: "s1", operation: "p3" };
    let trigger = AutomaticTrigger::SandboxPaused { sandbox: "s1", operation: "p3", origin: PauseOrigin::Inactivity };
    let observed = AvailableAction { subject: "owner", cause, action: AutomaticAction::Resume };
    let accepted = prepare_automatic_notice("owner", trigger, Some(observed));
    let foreign = prepare_automatic_notice("owner", trigger, Some(AvailableAction { subject: "other", ..observed }));
    let stale = prepare_automatic_notice("owner", trigger, Some(AvailableAction {
        cause: AutomaticCause::Pause { sandbox: "s1", operation: "p2" }, ..observed
    }));
    let wrong_action = prepare_automatic_notice("owner", trigger, Some(AvailableAction { action: AutomaticAction::AddCredit, ..observed }));
    let absent = prepare_automatic_notice("owner", trigger, None);
    let credit = AutomaticTrigger::CreditUsedUp { issuer: edge, service: edge, episode: "1" };
    let payable = AvailableAction { subject: "owner",
        cause: AutomaticCause::ExhaustedCredit { issuer: edge, service: edge, episode: "1" },
        action: AutomaticAction::AddCredit };
    let billable = prepare_automatic_notice("owner", credit, Some(payable));
    let ghost exact = match accepted { Some((subject, notice)) => subject@ == "owner"@ && notice == AutomaticNotice { cause, destination: AutomaticDestination::Sandbox("s1"), kind: AutomaticKind::SandboxPaused, action: AutomaticAction::Resume }, None => false };
    assert(exact && foreign is None && stale is None && wrong_action is None && absent is None && billable is Some); // checks automatic_recipient_result with automatic_triggers::check_automatic_recipient in automatic_notices_require_the_exact_actionable_owner_and_cause
}

pub fn check_automatic_upsert() {
    proof {
        reveal_strlit("owner");
        reveal_strlit("a1");
        reveal_strlit("r1");
        reveal_strlit("agent_approval_needed");
        reveal_strlit("$setOnInsert");
        assert(vstd::utf8::encode_utf8("owner"@).len() == 5) by(compute);
        assert(vstd::utf8::encode_utf8("a1"@).len() == 2) by(compute);
        assert(vstd::utf8::encode_utf8("r1"@).len() == 2) by(compute);
    }
    let trigger = AutomaticTrigger::AgentApproval { agent: "a1", request: "r1" };
    let action = AvailableAction { subject: "owner", cause: AutomaticCause::Approval { agent: "a1", request: "r1" }, action: AutomaticAction::ReviewApproval };
    let write = plan_automatic_upsert("owner", trigger, Some(action));
    let missing = plan_automatic_upsert("owner", trigger, None);
    let ghost exact = match write {
        Some(row) => row.key.kind@ == "agent_approval_needed"@ && row.key.object == "a1"
            && row.key.cause == CauseIdentity::Id("r1") && row.recipient@ == "owner"@
            && row.upsert && row.insert_only@ == "$setOnInsert"@,
        None => false,
    };
    assert(exact && missing is None); // checks automatic_upsert_result with automatic_triggers::check_automatic_upsert in automatic_upsert_is_insert_only_and_scoped_to_the_cause
}

pub fn check_credit_notice_identities(short: &str, edge: &str, oversize: &str)
    requires
        vstd::utf8::encode_utf8(short@).len() == 255,
        vstd::utf8::encode_utf8(edge@).len() == 256,
        vstd::utf8::encode_utf8(oversize@).len() == 257,
{
    let edge_service = credit_notice_identities_valid(short, edge);
    let edge_issuer = credit_notice_identities_valid(edge, short);
    let long_service = credit_notice_identities_valid(short, oversize);
    let long_issuer = credit_notice_identities_valid(oversize, short);
    assert(edge_service && edge_issuer && !long_service && !long_issuer); // checks credit_notice_identities_result with automatic_triggers::check_credit_notice_identities in credit_notice_staging_accepts_configured_bounds_and_requires_a_write
}

pub fn check_automatic_stage(edge: &str)
    requires vstd::utf8::encode_utf8(edge@).len() == 256,
{
    proof {
        reveal_strlit("payer");
        reveal_strlit("1");
        reveal_strlit("credit_used_up");
        reveal_strlit("$setOnInsert");
        assert(vstd::utf8::encode_utf8("payer"@).len() == 5) by(compute);
        assert(vstd::utf8::encode_utf8("1"@).len() == 1) by(compute);
    }
    let credit = AutomaticTrigger::CreditUsedUp { issuer: edge, service: edge, episode: "1" };
    let evidence = AvailableAction { subject: "payer",
        cause: AutomaticCause::ExhaustedCredit { issuer: edge, service: edge, episode: "1" },
        action: AutomaticAction::AddCredit };
    let staged = plan_automatic_stage("payer", credit, Some(evidence));
    let missing = plan_automatic_stage("payer", credit, None);
    let approval = AutomaticTrigger::AgentApproval { agent: "a1", request: "r1" };
    let ignored = plan_automatic_stage("payer", approval, None);
    let ghost exact = match staged {
        Ok(Some(row)) => row.key.kind@ == "credit_used_up"@ && row.key.object == edge
            && row.key.cause == CauseIdentity::BillingEpisode { owner: row.recipient, service: edge, id: "1" }
            && row.recipient@ == "payer"@ && row.upsert && row.insert_only@ == "$setOnInsert"@,
        _ => false,
    };
    assert(exact && missing is Err && ignored == Ok(None)); // checks automatic_stage_result with automatic_triggers::check_automatic_stage in credit_notice_staging_accepts_configured_bounds_and_requires_a_write
}

pub fn check_automatic_copy() {
    proof {
        reveal_strlit("v1");
        reveal_strlit("v2");
    }
    let off = plan_automatic_copy(AutomaticKind::FirstReminder, DeletionPolicy::Off, RetainedRuntime::Unavailable);
    let on = plan_automatic_copy(AutomaticKind::SecondReminder, DeletionPolicy::On { earliest_at: Some(90) }, RetainedRuntime::Unavailable);
    let missing = plan_automatic_copy(AutomaticKind::SecondReminder, DeletionPolicy::On { earliest_at: None }, RetainedRuntime::Unavailable);
    let paused = plan_automatic_copy(AutomaticKind::RuntimeUpdateFailed, DeletionPolicy::Off, RetainedRuntime::Paused { version: "v1" });
    let running = plan_automatic_copy(AutomaticKind::RuntimeUpdateFailed, DeletionPolicy::Off, RetainedRuntime::Running { version: "v2" });
    assert(off == Some(AutomaticCopy::FirstReminder) && on == Some(AutomaticCopy::SecondReminderWithDeletion { earliest_at: 90 }) && missing is None && paused == Some(AutomaticCopy::RuntimeUpdateFailedPaused { version: "v1" }) && running == Some(AutomaticCopy::RuntimeUpdateFailedRunning { version: "v2" })); // checks automatic_copy_result with automatic_triggers::check_automatic_copy in automatic_copy_uses_current_policy_and_retained_runtime
}

pub fn check_automatic_text() {
    let off = automatic_text_parts(AutomaticCopy::FirstReminder, "Studio");
    let on = automatic_text_parts(AutomaticCopy::SecondReminderWithDeletion { earliest_at: 90 }, "Studio");
    let failed = automatic_text_parts(AutomaticCopy::RuntimeUpdateFailedPaused { version: "v1" }, "Studio");
    assert(off@ =~= seq![TextPart::Text("Studio"), TextPart::Text(" has been paused for 30 days. Resume it if you still need it."), TextPart::Text(""), TextPart::Text(""), TextPart::Text("")] && on@[2] == TextPart::DeletionDate(90) && failed@[3] == TextPart::Text("v1") && failed@[4] == TextPart::Text(" and is paused.")); // checks automatic_text_result with automatic_triggers::check_automatic_text in automatic_text_parts_use_name_date_and_retained_version
}

pub fn check_published_notice() {
    proof {
        reveal_strlit("pausing");
        reveal_strlit("paused");
        reveal_strlit("inactivity");
        reveal_strlit("prepaid_funding");
        reveal_strlit("rotating");
        reveal_strlit("active");
        reveal_strlit("waiting_approval");
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    let before = ResourceObservation { id: "s1", owner: "owner", status: "pausing" };
    let after = ResourceObservation { status: "paused", ..before };
    let paused = plan_published_notice(before, after, PublishedCause::SandboxPause { operation: "op", retained_origin: Some("inactivity") });
    let funding = plan_published_notice(before, after, PublishedCause::SandboxPause { operation: "op", retained_origin: Some("prepaid_funding") });
    let rotated = ResourceObservation { status: "rotating", ..before };
    let finished = plan_published_notice(rotated, ResourceObservation { status: "active", ..after }, PublishedCause::RuntimeUpdate { operation: "op", rollback: false });
    let failed = plan_published_notice(rotated, after, PublishedCause::RuntimeUpdate { operation: "op", rollback: true });
    let foreign = plan_published_notice(rotated, ResourceObservation { owner: "other", ..after }, PublishedCause::RuntimeUpdate { operation: "op", rollback: true });
    let approval = plan_published_notice(before, ResourceObservation { status: "waiting_approval", ..after }, PublishedCause::PendingApproval { agent: "s1", request: "r1" });
    assert(paused is Some && paused->Some_0.trigger == AutomaticTrigger::SandboxPaused { sandbox: "s1", operation: "op", origin: PauseOrigin::Inactivity } && funding is None && finished is Some && finished->Some_0.trigger == AutomaticTrigger::RuntimeUpdateFinished { sandbox: "s1", operation: "op" } && failed is Some && failed->Some_0.trigger == AutomaticTrigger::RuntimeUpdateFailed { sandbox: "s1", operation: "op" } && foreign is None && approval is Some && approval->Some_0.trigger == AutomaticTrigger::AgentApproval { agent: "s1", request: "r1" }); // checks published_notice_result with automatic_triggers::check_published_notice in automatic_publication_uses_only_actionable_post_images
}

}
