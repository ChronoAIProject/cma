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

/// The durable record of an UpdateSettings operation, when there is one.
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

/// A settings replay in either observation requires the same full operation in both.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_settings_replay_rule(observed, current, result)))]
pub fn same_settings_replay(
    observed: Option<SettingsReplay<'_>>,
    current: Option<SettingsReplay<'_>>,
) -> bool {
    use SettingsDelivery::{DispatchFenced, RecoveryRequired};

    let observed_pending = matches!(
        observed,
        Some(SettingsReplay {
            delivery: DispatchFenced | RecoveryRequired,
            ..
        })
    );
    let current_pending = matches!(
        current,
        Some(SettingsReplay {
            delivery: DispatchFenced | RecoveryRequired,
            ..
        })
    );
    if !observed_pending && !current_pending {
        return true;
    }
    let (Some(observed), Some(current)) = (observed, current) else {
        return false;
    };
    // Remaining states cannot agree with a pending state.
    let same_delivery = matches!(
        (observed.delivery, current.delivery),
        (DispatchFenced, DispatchFenced) | (RecoveryRequired, RecoveryRequired)
    );
    if !same_delivery
        || observed.sequence != current.sequence
        || observed.runtime_generation != current.runtime_generation
        || observed.turn_sequence != current.turn_sequence
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 15,
            forall|i: int| 0 <= i < index
                ==> equal_setting_field(#[trigger] observed.evidence@[i], current.evidence@[i]),
        decreases 15 - index,
    ))]
    while index < 15 {
        let matches = match (observed.evidence[index], current.evidence[index]) {
            (None, None) => true,
            (Some(observed), Some(current)) => observed == current,
            _ => false,
        };
        if !matches {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let mismatch = index as int;
                assert(!equal_setting_field(
                    observed.evidence@[mismatch],
                    current.evidence@[mismatch],
                ));
                assert(!(forall|i: int| 0 <= i < 15
                    ==> equal_setting_field(#[trigger] observed.evidence@[i], current.evidence@[i])));
            }
            return false;
        }
        index += 1;
    }
    true
}
