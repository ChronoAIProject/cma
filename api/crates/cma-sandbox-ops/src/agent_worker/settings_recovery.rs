#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("settings_recovery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SettingsDelivery {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

/// The durable record of an UpdateSettings operation selected for replay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SettingsReplay<'a> {
    pub delivery: SettingsDelivery,
    pub sequence: u64,
    pub runtime_generation: u64,
    pub turn_sequence: u64,
    /// Original effect timestamps, failure data, desired settings and previous settings.
    pub evidence: [Option<&'a str>; 15],
}

/// If either observation selected a replay, both must select the same full operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_settings_replay_rule(observed, current, result)))]
pub fn same_settings_replay(
    observed: Option<SettingsReplay<'_>>,
    current: Option<SettingsReplay<'_>>,
) -> bool {
    use SettingsDelivery::*;

    let (before, after) = match (observed, current) {
        (None, None) => return true,
        (Some(before), Some(after)) => (before, after),
        _ => return false,
    };
    let same_delivery = matches!(
        (before.delivery, after.delivery),
        (DispatchFenced, DispatchFenced)
            | (WriteConfirmed, WriteConfirmed)
            | (ExecutionObserved, ExecutionObserved)
            | (PreWriteFailed, PreWriteFailed)
            | (RecoveryRequired, RecoveryRequired)
            | (RuntimeLost, RuntimeLost)
    );
    if !same_delivery
        || before.sequence != after.sequence
        || before.runtime_generation != after.runtime_generation
        || before.turn_sequence != after.turn_sequence
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 15,
            observed == Some(before), current == Some(after),
            forall|i: int| 0 <= i < index
                ==> equal_setting_field(#[trigger] before.evidence@[i], after.evidence@[i]),
        decreases 15 - index,
    ))]
    while index < 15 {
        let matches = match (before.evidence[index], after.evidence[index]) {
            (None, None) => true,
            (Some(observed), Some(current)) => observed == current,
            _ => false,
        };
        if !matches {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let mismatch = index as int;
                assert(!equal_setting_field(
                    before.evidence@[mismatch],
                    after.evidence@[mismatch],
                ));
                assert(!(forall|i: int| 0 <= i < 15
                    ==> equal_setting_field(#[trigger] before.evidence@[i], after.evidence@[i])));
                assert(same_settings_replay_rule(observed, current, false));
            }
            return false;
        }
        index += 1;
    }
    true
}
