//! Filter notification delivery against the runner's current placement observation.

use cma_kit_redis::WakeEvent;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("wake_bus_spec.rs");

/// A hint can only wake the currently assigned shard. Reconnection can wake an
/// already serving runner with local work scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_wake_rule(event, serving, owned@, result)))]
pub fn local_wake(event: WakeEvent, serving: bool, owned: &[u16]) -> bool {
    if !serving {
        return false;
    }
    match event {
        WakeEvent::Subscribed => !owned.is_empty(),
        WakeEvent::Discovery(shard) => {
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant serving,
                    event == WakeEvent::Discovery(shard),
                    index <= owned.len(),
                    forall |i: int| 0 <= i < index ==> #[trigger] owned@[i] != shard,
                decreases owned.len() - index,
            ))]
            while index < owned.len() {
                if owned[index] == shard {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        let witness = index as int;
                        assert(0 <= witness < owned@.len() && owned@[witness] == shard);
                        assert(exists |i: int| 0 <= i < owned@.len() && #[trigger] owned@[i] == shard);
                        assert(local_wake_rule(event, serving, owned@, true));
                    }
                    return true;
                }
                index += 1;
            }
            false
        }
    }
}
