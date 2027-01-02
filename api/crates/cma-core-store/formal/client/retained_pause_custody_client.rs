use cma_core_store::retained_pause_custody::{
    historical_pause_custody, pause_binding_custody, pause_digest, pause_digest_shape,
    HistoricalPause, PauseBinding, PauseEvidence, PauseReceipt,
};
use cma_operation_runner::workspace::displacement::WorkspaceRuntimePin;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn checks_exact_pause_digest_width_and_alphabet(uppercase: &[u8], bad: &[u8], short: &[u8])
    requires uppercase.len() == 64, bad.len() == 64, short.len() == 63,
        forall |i: int| 0 <= i < 64 ==> #[trigger] uppercase@[i] == 65,
        bad@[63] == 71,
{
    let good = pause_digest(uppercase);
    let wrong_digit = pause_digest(bad);
    let wrong_width = pause_digest(short);
    assert(good is Exact && wrong_digit is NotHex && wrong_width is WrongWidth); // checks pause_digest_result with retained_pause_custody_client::checks_exact_pause_digest_width_and_alphabet in retained_pause_custody::pause_digest_accepts_both_hex_cases_at_exact_width
}

pub fn recorded_pause_reads_only_its_binding_and_accepts_only_exact_receipt(digest: &str)
    requires pause_digest_shape(digest.spec_bytes()),
{
    proof {
        reveal_strlit("pause"); reveal_strlit("saved"); reveal_strlit("old");
        reveal_strlit("boot-old"); reveal_strlit("boot-new"); reveal_strlit("");
    }
    let pause = PauseEvidence {
        operation: "pause", fence: 17, terminal_digest: digest, receipt_digest: "saved",
        generation: 5, boot: "boot-old",
    };
    let exact = PauseBinding { generation: Some(5), boot: Some("boot-old") };
    let wrong = PauseBinding { generation: Some(5), boot: Some("boot-new") };
    let read = pause_binding_custody(pause, Some(exact), true, PauseReceipt::Unread);
    let accepted = pause_binding_custody(pause, Some(exact), true, PauseReceipt::Observed(Some("saved")));
    let wrong_receipt = pause_binding_custody(pause, Some(exact), true, PauseReceipt::Observed(Some("old")));
    let failed_receipt = pause_binding_custody(pause, Some(exact), true, PauseReceipt::Observed(None));
    let wrong_boot = pause_binding_custody(pause, Some(wrong), true, PauseReceipt::Unread);
    let absent = pause_binding_custody(pause, None, true, PauseReceipt::Observed(Some("saved")));
    let unrecorded = PauseEvidence { operation: "", fence: 0, terminal_digest: "", ..pause };
    let recorded_refuses = pause_binding_custody(unrecorded, Some(exact), true, PauseReceipt::Unread);
    let binding_reads = pause_binding_custody(unrecorded, Some(exact), false, PauseReceipt::Unread);
    let ghost observed = read is ReadReceipt && accepted is Accepted && failed_receipt is Refused
        && wrong_receipt is Refused && wrong_boot is Refused && absent is Refused
        && recorded_refuses is Refused && binding_reads is ReadReceipt;
    assert(observed); // checks pause_binding_custody_result with retained_pause_custody_client::recorded_pause_reads_only_its_binding_and_accepts_only_exact_receipt in retained_pause_custody::recorded_binding_refuses_before_digest_and_requires_exact_readback
}

pub fn history_needs_prior_exact_pause_and_original_pinned_runtime(digest: &str)
    requires pause_digest_shape(digest.spec_bytes()),
{
    proof {
        reveal_strlit("pause"); reveal_strlit("revive"); reveal_strlit("boot-old");
        reveal_strlit("home"); reveal_strlit("other"); reveal_strlit("foreign");
        reveal_strlit("runtime"); reveal_strlit("other-runtime"); reveal_strlit("sbx");
    }
    let pause = PauseEvidence {
        operation: "pause", fence: 17, terminal_digest: digest, receipt_digest: digest,
        generation: 5, boot: "boot-old",
    };
    let pin = WorkspaceRuntimePin {
        sandbox_id: "sbx", runtime_id: "runtime", generation: 5, boot_id: "boot-old", home_identity: "home",
    };
    let old = HistoricalPause {
        previous: (MajorOpKind::PauseSandbox, OpExecPhase::Executing, "pause", 17),
        original: PauseBinding { generation: Some(5), boot: Some("boot-old") },
        pinned: pin, paused: pin, successor_home: "home",
    };
    let wrong_home = HistoricalPause { successor_home: "foreign", ..old };
    let wrong_lease = HistoricalPause { previous: (MajorOpKind::PauseSandbox, OpExecPhase::Executing, "other", 17), ..old };
    let wrong_pin = HistoricalPause { pinned: WorkspaceRuntimePin { runtime_id: "other-runtime", ..pin }, ..old };
    let read = historical_pause_custody(pause, ("revive", 18), Some(old), PauseReceipt::Unread);
    let read_at_equal_fence = historical_pause_custody(pause, ("revive", 17), Some(old), PauseReceipt::Unread);
    let accepted = historical_pause_custody(pause, ("revive", 18), Some(old), PauseReceipt::Observed(Some(digest)));
    let same_fence = historical_pause_custody(pause, ("revive", 17), Some(old), PauseReceipt::Observed(Some(digest)));
    let foreign_home = historical_pause_custody(pause, ("revive", 18), Some(wrong_home), PauseReceipt::Observed(Some(digest)));
    let foreign_pin = historical_pause_custody(pause, ("revive", 18), Some(wrong_pin), PauseReceipt::Observed(Some(digest)));
    let foreign_lease = historical_pause_custody(pause, ("revive", 18), Some(wrong_lease), PauseReceipt::Unread);
    let precedence = historical_pause_custody(pause, ("revive", 18), None, PauseReceipt::Unread);
    let same_operation = historical_pause_custody(pause, ("pause", 18), None, PauseReceipt::Unread);
    let ghost observed = read is ReadReceipt && read_at_equal_fence is ReadReceipt && accepted is Accepted
        && same_fence is Refused && foreign_home is Refused && foreign_lease is Refused
        && foreign_pin is Refused && precedence is Accepted && same_operation is Refused;
    assert(observed); // checks historical_pause_custody_result with retained_pause_custody_client::history_needs_prior_exact_pause_and_original_pinned_runtime in retained_pause_custody::historical_pause_reads_only_after_lease_and_admits_only_complete_pin
}

}
