use cma_core_store::retained_pause_custody::{
    pause_digest_shape, HistoricalPause, PauseBinding, PauseEvidence,
};
use cma_core_store::retained_pause_custody::observation::{
    pause_receipt_custody, PauseReceiptSubject,
};
use cma_operation_runner::workspace::displacement::WorkspaceRuntimePin;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_pause_receipt_custody(digest: &str, other: &str)
    requires pause_digest_shape(digest.spec_bytes()), other@ != digest@,
{
    proof {
        reveal_strlit("pause"); reveal_strlit("revive"); reveal_strlit("boot");
        reveal_strlit("home");
    }
    let pause = PauseEvidence {
        operation: "pause", fence: 17, terminal_digest: digest, receipt_digest: digest,
        generation: 5, boot: "boot",
    };
    let binding = PauseBinding { generation: Some(5), boot: Some("boot") };
    let subject = PauseReceiptSubject::Binding(Some(binding), true);
    let absent = PauseReceiptSubject::Binding(None, true);
    let pinned = WorkspaceRuntimePin {
        sandbox_id: "sandbox", runtime_id: "runtime", generation: 5, boot_id: "boot",
        home_identity: "home",
    };
    let history = HistoricalPause {
        previous: (MajorOpKind::PauseSandbox, OpExecPhase::Executing, "pause", 17),
        original: binding, pinned, paused: pinned, successor_home: "home",
    };
    let historical = PauseReceiptSubject::Historical(("revive", 18), history);
    let equal_fence = PauseReceiptSubject::Historical(("revive", 17), history);
    let read = pause_receipt_custody::<u8>(pause, subject, None);
    let receipt = pause_receipt_custody::<u8>(pause, subject, Some(Ok(digest)));
    let failure = pause_receipt_custody(pause, subject, Some(Err(7u8)));
    let other_receipt = pause_receipt_custody::<u8>(pause, subject, Some(Ok(other)));
    let no_source = pause_receipt_custody::<u8>(pause, absent, None);
    let historical_receipt = pause_receipt_custody::<u8>(pause, historical, Some(Ok(digest)));
    let historical_failure = pause_receipt_custody(pause, historical, Some(Err(7u8)));
    let chronological_read = pause_receipt_custody::<u8>(pause, equal_fence, None);
    let chronological_refusal = pause_receipt_custody::<u8>(pause, equal_fence, Some(Ok(digest)));
    let ghost exact = read is ReadReceipt && receipt is Accepted && failure is Refused
        && other_receipt is Refused && no_source is Refused && historical_receipt is Accepted
        && historical_failure is Refused && chronological_read is ReadReceipt
        && chronological_refusal is Refused;
    assert(exact); // checks pause_receipt_custody_result with retained_pause_observation_client::check_pause_receipt_custody in retained_pause_custody::pause_receipt_digest_distinguishes_unread_failed_and_changed
}

}
