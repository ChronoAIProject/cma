use cma_operation_runner::workspace::displacement::same_workspace_runtime_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn pause_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn pause_digest_shape(bytes: Seq<u8>) -> bool {
    bytes.len() == 64 && forall |i: int| 0 <= i < 64 ==> pause_hex_byte(#[trigger] bytes[i])
}

pub open spec fn pause_digest_result(bytes: Seq<u8>, result: PauseDigestShape) -> bool {
    &&& (result is Exact) == pause_digest_shape(bytes)
    &&& (result is WrongWidth) == (bytes.len() != 64)
}

pub open spec fn exact_pause_binding(
    pause: PauseEvidence<'_>, binding: Option<PauseBinding<'_>>, recorded_stop: bool,
) -> bool {
    &&& binding matches Some(binding)
        && binding.generation == Some(pause.generation)
        && (binding.boot matches Some(boot) && boot@ == pause.boot@)
    &&& recorded_stop ==> pause.operation@.len() > 0 && pause.fence > 0
        && pause_digest_shape(pause.terminal_digest.spec_bytes())
}

pub open spec fn exact_pause_receipt(pause: PauseEvidence<'_>, receipt: PauseReceipt<'_>) -> bool {
    receipt matches PauseReceipt::Observed(Some(actual)) && actual@ == pause.receipt_digest@
}

pub open spec fn pause_binding_custody_result(
    pause: PauseEvidence<'_>, binding: Option<PauseBinding<'_>>, recorded_stop: bool,
    receipt: PauseReceipt<'_>, result: PauseCustody,
) -> bool {
    let matches = exact_pause_binding(pause, binding, recorded_stop);
    &&& (result is ReadReceipt) == (matches && receipt is Unread)
    &&& (result is Accepted) == (matches && exact_pause_receipt(pause, receipt))
}

pub open spec fn historical_pause_custody_result(
    pause: PauseEvidence<'_>, revive: (&str, u64), history: Option<HistoricalPause<'_>>,
    receipt: PauseReceipt<'_>, result: PauseCustody,
) -> bool {
    let chronology = 0 < pause.fence < revive.1
        && 0 < pause.operation@.len() && 0 < revive.0@.len() && pause.operation@ != revive.0@
        && pause_digest_shape(pause.terminal_digest.spec_bytes())
        && pause_digest_shape(pause.receipt_digest.spec_bytes());
    match history {
        None => !(result is ReadReceipt) && (result is Accepted) == chronology,
        Some(history) => {
            let previous = history.previous;
            let source = previous.0 is PauseSandbox && previous.1 is Executing
                && previous.2@.len() > 0 && previous.2@ == pause.operation@ && previous.3 == pause.fence
                && exact_pause_binding(pause, Some(history.original), false);
            &&& (result is ReadReceipt) == (source && receipt is Unread)
            &&& (result is Accepted) == (source && chronology && exact_pause_receipt(pause, receipt)
                && history.successor_home@ == history.pinned.home_identity@
                && same_workspace_runtime_rule(history.pinned, history.paused, true))
        },
    }
}

}
