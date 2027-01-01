use cma_sandbox_adapter::hosted_acp_watch_policy::*;
use vstd::prelude::*;

verus! {

pub fn legacy_observer() {
    let original = legacy_watch_receiver(WatchReceiverSource::Legacy(23u8));
    let admitted = legacy_watch_receiver::<u8>(WatchReceiverSource::Admitted);
    assert(original == Some(23) && admitted is None); // checks legacy_watch_receiver_rule with acp_watch_policy::legacy_observer in acp_watch_policy::legacy_observer_uses_the_original_sender
}

}
