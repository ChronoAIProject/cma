use cma_core_store::operation_rules::startup_readback_rules::*;
use vstd::prelude::*;

verus! {

pub fn log_head(claim: u64) {
    let legacy = startup_ready_log_head(claim, ReadyLogHead::Missing, ReadyLogHead::Missing);
    let exact = startup_ready_log_head(8, ReadyLogHead::Recorded(8), ReadyLogHead::Recorded(8));
    let foreign = startup_ready_log_head(8, ReadyLogHead::Recorded(7), ReadyLogHead::Recorded(9));
    assert(legacy == Some(claim) && exact == Some(8) && foreign is None); // checks startup_ready_log_head_rule with startup_readback_rules_client::log_head in startup_readback_rules::ready_log_head_accepts_only_exact_numbered_or_legacy_pairs
    let malformed = startup_ready_log_head(8, ReadyLogHead::Missing, ReadyLogHead::Invalid);
    let older = startup_ready_log_head(8, ReadyLogHead::Recorded(8), ReadyLogHead::Recorded(7));
    assert(malformed is None && older is None);
}

pub fn readback() {
    let command = 19u16;
    let exact = ReadyReadback {
        receipt: Some(ReadyReceiptRead::ExactClaim), parents: Some(true),
        publication: Some(true), worktree: Some(true), first_command: Some(true),
        expected_command: Some(&command), release: Some(true), event: Some(true),
        log_authority: Some(true), segmented_log: Some(ReadyLogRead::Legacy),
        legacy_first: Some(true), legacy_second: Some(true),
    };
    let missing_event = startup_ready_readback_step(&ReadyReadback { event: None, ..exact });
    let both_logs = startup_ready_readback_step(&exact);
    assert(missing_event is ReadEvent && both_logs is Replayed); // checks startup_ready_readback_rule with startup_readback_rules_client::readback in startup_readback_rules::ready_readback_requires_every_effect_in_order
    let missing_second = startup_ready_readback_step(&ReadyReadback { legacy_second: None, ..exact });
    let wrong_second = startup_ready_readback_step(&ReadyReadback { legacy_second: Some(false), ..exact });
    let before_release = startup_ready_readback_step(&ReadyReadback { release: None, ..exact });
    assert(missing_second is ReadLegacySecond && wrong_second is Unresolved);
    assert(before_release == ReadyReadbackStep::CheckRelease(&command));
    let foreign = startup_ready_readback_step(&ReadyReadback {
        receipt: Some(ReadyReceiptRead::ForeignClaim), ..exact
    });
    assert(foreign is Superseded);
}

}
