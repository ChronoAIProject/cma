#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("wake_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeEvent {
    Subscribed,
    Discovery(u16),
}

/// Encode version one, the discovery class, and a big-endian shard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures encoded_wake_rule(shard, bucket_count, result)))]
pub fn encode(shard: u16, bucket_count: u16) -> Option<[u8; 4]> {
    if shard >= bucket_count {
        return None;
    }
    Some([1, 1, (shard / 256) as u8, (shard % 256) as u8])
}

/// Accept only the exact discovery frame and an in-range shard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decoded_wake_rule(bytes@, bucket_count, result)))]
pub fn decode(bytes: &[u8], bucket_count: u16) -> Option<u16> {
    if bytes.len() != 4 || bytes[0] != 1 || bytes[1] != 1 {
        return None;
    }
    let shard = (bytes[2] as u16) * 256 + bytes[3] as u16;
    if shard < bucket_count {
        Some(shard)
    } else {
        None
    }
}

/// Decode only a push addressed to the exact topic this replica subscribed to.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures topic_wake_rule(topic@, subscribed@, bytes@, bucket_count, result)))]
pub fn topic_wake(topic: &[u8], subscribed: &[u8], bytes: &[u8], bucket_count: u16) -> Option<u16> {
    if topic.len() != subscribed.len() {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= topic.len(),
            topic.len() == subscribed.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] topic@[i] == subscribed@[i],
        decreases topic.len() - index,
    ))]
    while index < topic.len() {
        if topic[index] != subscribed[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(topic@[index as int] != subscribed@[index as int]);
            }
            return None;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(topic@ =~= subscribed@);
    }
    decode(bytes, bucket_count)
}

/// Admit at most one remote notification per 100 ms across the local lanes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wake_deadline_rule(now, next, result)))]
pub fn wake_deadline(now: u64, next: u64) -> Option<u64> {
    if now < next {
        return None;
    }
    now.checked_add(100)
}
