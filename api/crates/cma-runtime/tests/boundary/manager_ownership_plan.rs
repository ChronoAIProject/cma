use cma_runtime::manager_ownership_plan::*;
use cma_runtime::observed_owner::{ObservedOwner, OwnerIdentity};

fn agent(epoch: u64) -> ObservedOwner<'static> {
    ObservedOwner {
        protocol: 1,
        member: "instance",
        epoch,
        identity: OwnerIdentity::Agent { agent: "a" },
    }
}

#[test]
fn manager_record_path_contract() {
    let agent = manager_record_path(ManagerScope::Agent("a"));
    let empty = manager_record_path(ManagerScope::Agent(""));
    let sandbox = manager_record_path(ManagerScope::Sandbox("s"));
    assert!(
        agent == ManagerRecordPath::HashAgent("a")
            && empty == ManagerRecordPath::Refuse
            && sandbox == ManagerRecordPath::Literal("sandbox.json")
    );
}

#[test]
fn manager_gate_full_contract() {
    let free = manager_gate_full(4095);
    let full = manager_gate_full(4096);
    assert!(!free && full);
}

#[test]
fn manager_inspect_gate_contract() {
    let held = manager_inspect_gate(2);
    let unheld = manager_inspect_gate(1);
    assert!(!held && unheld);
}

#[test]
fn manager_challenge_limit_contract() {
    let room = manager_challenge_limit(15);
    let full = manager_challenge_limit(16);
    assert!(room && !full);
}

#[test]
fn manager_live_deadline_contract() {
    let before = manager_live_deadline(Some(1));
    let at = manager_live_deadline(Some(0));
    let after = manager_live_deadline(None);
    assert!(before && !at && !after);
}

#[test]
fn manager_refresh_contract() {
    let owner = agent(7);
    let current = manager_refresh(Some(owner), owner, true, false, true);
    let retired = manager_refresh(Some(owner), owner, true, true, true);
    let foreign = manager_refresh(Some(owner), agent(8), true, false, true);
    assert!(current && !retired && !foreign);
}

#[test]
fn manager_challenge_contract() {
    let owner = agent(7);
    let read = manager_challenge(owner, owner, None);
    let admitted = manager_challenge(owner, owner, Some(Some(1)));
    let stale = manager_challenge(owner, owner, Some(Some(0)));
    let foreign = manager_challenge(owner, agent(8), None);
    assert!(
        read == ManagerChallenge::ReadClock
            && admitted == ManagerChallenge::Confirm
            && stale == ManagerChallenge::Refuse
            && foreign == ManagerChallenge::Refuse
    );
}

#[test]
fn manager_confirm_revision_contract() {
    let owner = agent(7);
    let renew = manager_confirm_revision(9, Some(owner), owner, true);
    let replace = manager_confirm_revision(9, Some(owner), agent(8), true);
    let over = manager_confirm_revision(u64::MAX, None, owner, false);
    assert!(renew == Some(9u64) && replace == Some(10u64) && over.is_none());
}

#[test]
fn manager_confirm_record_contract() {
    let record = manager_confirm_record(7u64, 9);
    assert!(record.owner == 7 && record.required && !record.retired && record.revision == 9);
}

#[test]
fn manager_revoke_record_contract() {
    let retired = manager_revoke_record(7u64, 9);
    let over = manager_revoke_record(7u64, u64::MAX);
    assert!(
        retired
            == Some(ManagerRecord {
                owner: 7u64,
                required: true,
                retired: true,
                revision: 10
            })
            && over.is_none()
    );
}

#[test]
fn manager_persist_confirmation_contract() {
    let first = manager_persist_confirmation(false);
    let refresh = manager_persist_confirmation(true);
    assert!(first && !refresh);
}

#[test]
fn manager_publish_failure_contract() {
    let saved = manager_publish_failure::<u64, u64>(7, Ok(()));
    let failed = manager_publish_failure(7u64, Err(9u64));
    assert!(
        saved.is_ok()
            && failed
                == Err((
                    9,
                    [
                        ManagerPublicationEffect::RetainRecord(7),
                        ManagerPublicationEffect::ClearDeadline,
                        ManagerPublicationEffect::ClearChallenges,
                        ManagerPublicationEffect::Notify
                    ]
                ))
    );
}

#[test]
fn manager_watermark_contract() {
    let absent = manager_watermark::<u64>(ManagerWatermarkInput::Empty, false);
    let retired = manager_watermark(ManagerWatermarkInput::Sandbox(7u64), true);
    let foreign = manager_watermark::<u64>(ManagerWatermarkInput::Agent, false);
    assert!(
        absent == ManagerWatermark::Absent
            && retired == ManagerWatermark::Present(7u64, true)
            && foreign == ManagerWatermark::Refuse
    );
}

#[test]
fn manager_session_agent_contract() {
    let same = manager_session_agent("a", Some("a"));
    let foreign = manager_session_agent("a", Some("b"));
    let absent = manager_session_agent("a", None);
    assert!(same && !foreign && absent);
}

#[test]
fn manager_scope_contract() {
    let same = manager_scope(ManagerScope::Agent("a"), agent(7));
    let foreign = manager_scope(ManagerScope::Agent("b"), agent(7));
    let sandbox = manager_scope(ManagerScope::Sandbox("a"), agent(7));
    assert!(same && !foreign && !sandbox);
}

#[test]
fn manager_deadline_source_contract() {
    let prior = manager_deadline_source(true, Some(1));
    let equal = manager_deadline_source(true, Some(0));
    let fresh = manager_deadline_source(false, Some(1));
    assert!(
        prior == ManagerDeadline::Prior
            && equal == ManagerDeadline::Challenge
            && fresh == ManagerDeadline::Challenge
    );
}
