//! Preserve the watch receiver only when the original sender is legacy.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_watch_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WatchReceiverSource<T> {
    Legacy(T),
    Admitted,
}

#[cfg_attr(verus_keep_ghost, verus_spec(observer => ensures legacy_watch_receiver_rule(sender, observer)))]
pub fn legacy_watch_receiver<T>(sender: WatchReceiverSource<T>) -> Option<T> {
    match sender {
        WatchReceiverSource::Legacy(sender) => Some(sender),
        WatchReceiverSource::Admitted => None,
    }
}
