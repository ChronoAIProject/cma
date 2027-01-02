use cma_operation_runner::fenced_timeout::provision_store_rules::{
    cold_home_ack_write, cold_home_grant, cold_home_replay, cold_publication_receipt_matches,
    cold_roster_publication, ColdHomeAck, ColdHomeAckObservation, ColdHomeGrant,
    ColdHomeGrantObservation, ColdHomeMarker, ColdRosterAction, ColdRosterObservation,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn check_cold_publication_receipt(
    kind: MajorOpKind, current: u64, original: &str, returned: u64, reply: &str,
) {
    let result = cold_publication_receipt_matches(kind, current, original, returned, reply);
    let selected = cold_publication_receipt_matches(MajorOpKind::ProvisionSandbox, 9, "initial", 9, "initial");
    let wrong_key = cold_publication_receipt_matches(MajorOpKind::ProvisionSandbox, 9, "initial", 9, "replaced");
    let wrong_fence = cold_publication_receipt_matches(MajorOpKind::ProvisionSandbox, 9, "initial", 8, "initial");
    let wrong_kind = cold_publication_receipt_matches(MajorOpKind::ClaimPreparedSandbox, 9, "initial", 9, "initial");
    let ghost authorized = kind is ProvisionSandbox && returned == current && reply@ == original@;
    assert((result <==> authorized) && selected && !wrong_key && !wrong_fence && !wrong_kind); // checks cold_publication_receipt_result with provision_store_client::check_cold_publication_receipt in fenced_timeout::provision_store::bootstrap_receipt_keeps_the_original_key_and_current_fence
}

pub fn check_cold_home_replay(marker: ColdHomeMarker, acknowledgement: ColdHomeAck) {
    let ghost fully_qualified = marker is SingleSend && (acknowledgement matches ColdHomeAck::Qualified(exact) && exact);
    let route = cold_home_replay(marker, acknowledgement);
    let observe = cold_home_replay(ColdHomeMarker::Legacy, ColdHomeAck::Absent);
    let decode = cold_home_replay(ColdHomeMarker::Legacy, ColdHomeAck::Stored);
    let legacy = cold_home_replay(ColdHomeMarker::Legacy, ColdHomeAck::Decoded);
    let verify = cold_home_replay(ColdHomeMarker::SingleSend, ColdHomeAck::Decoded);
    let accepted = cold_home_replay(ColdHomeMarker::SingleSend, ColdHomeAck::Qualified(true));
    let refused = cold_home_replay(ColdHomeMarker::SingleSend, ColdHomeAck::Qualified(false));
    assert((route is Accept <==> fully_qualified) && observe is Observe && decode is Decode && legacy is Conflict && verify is VerifyOriginal && accepted is Accept && refused is Conflict); // checks cold_home_replay_result with provision_store_client::check_cold_home_replay in fenced_timeout::provision_store::home_replay_decodes_before_refusing_legacy_acknowledgements
}

pub fn check_cold_home_grant(matched: u64) {
    let any = cold_home_grant::<u64>(ColdHomeGrantObservation::WriteMatched(matched));
    let closed = cold_home_grant::<u64>(ColdHomeGrantObservation::Phase(OpExecPhase::FencingRollback));
    let open = cold_home_grant::<u64>(ColdHomeGrantObservation::Phase(OpExecPhase::Executing));
    let old = cold_home_grant(ColdHomeGrantObservation::Read(Some(41u64)));
    let absent = cold_home_grant::<u64>(ColdHomeGrantObservation::Read(None));
    assert((any is First <==> matched == 1) && closed is Conflict && open is Write && (old matches ColdHomeGrant::Replay(row) && row == 41) && absent is NoGrant); // checks cold_home_grant_result with provision_store_client::check_cold_home_grant in fenced_timeout::provision_store::home_grant_and_late_ack_use_independent_cas_outcomes
}

pub fn check_cold_home_ack_write(matched: u64) {
    let any = cold_home_ack_write(ColdHomeAckObservation::WriteMatched(matched));
    let miss = cold_home_ack_write(ColdHomeAckObservation::WriteMatched(0));
    let same = cold_home_ack_write(ColdHomeAckObservation::CustodyFound(true));
    let moved = cold_home_ack_write(ColdHomeAckObservation::CustodyFound(false));
    assert((any is Retained <==> matched == 1) && miss is ReadCustody && same is Conflict && moved is Superseded); // checks cold_home_ack_write_result with provision_store_client::check_cold_home_ack_write in fenced_timeout::provision_store::home_grant_and_late_ack_use_independent_cas_outcomes
}

pub fn check_cold_roster_publication(declared: usize, rows: Vec<u64>) {
    let ghost original = rows@;
    let completed = cold_roster_publication::<u8, _>(declared, ColdRosterObservation::Admissions(rows));
    let missing = cold_roster_publication::<u8, u64>(1, ColdRosterObservation::Revisions(None));
    let empty = cold_roster_publication::<u8, u64>(0, ColdRosterObservation::Revisions(None));
    let maximal = cold_roster_publication::<u8, u64>(0, ColdRosterObservation::Slot(u16::MAX as usize));
    let overflow = cold_roster_publication::<u8, u64>(0, ColdRosterObservation::Slot(u16::MAX as usize + 1));
    assert((completed is Publish <==> original.len() == declared) && (completed matches ColdRosterAction::Publish(ready) ==> ready@ == original) && missing is Refuse && (empty matches ColdRosterAction::Publish(no_rows) && no_rows@.len() == 0) && (maximal matches ColdRosterAction::UseSlot(slot) && slot == u16::MAX) && overflow is Refuse); // checks cold_roster_publication_result with provision_store_client::check_cold_roster_publication in fenced_timeout::provision_store::cold_publication_requires_the_complete_pinned_roster
}

}
