use super::home_backup::valid_dns_label;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_backup_subdomain_spec.rs");

// RFC 1035 §§2.3.4 and 3.1: the 255-octet wire name limit leaves 253 text bytes without the root dot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const DNS_SUBDOMAIN_MAX_BYTES: usize = 253;

// Rule — A DNS subdomain has at most 253 bytes and every period-delimited label is valid.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures subdomain_rule(bytes@, accepted)))]
pub fn valid_dns_subdomain(bytes: &[u8]) -> bool {
    let len = bytes.len();
    if len > DNS_SUBDOMAIN_MAX_BYTES {
        return false;
    }
    let mut start = 0;
    let mut end = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= end <= len, len == bytes.len(), len <= 253,
            start == 0 || bytes@[start as int - 1] == b'.',
            forall|position: int| start <= position < end ==> (#[trigger] bytes@[position]) != b'.',
            forall|lo: int, hi: int| hi < end && #[trigger] label_segment(bytes@, lo, hi)
                ==> super::home_backup::dns_label_rule(bytes@.subrange(lo, hi), true),
        decreases len - end
    ))]
    loop {
        if end == len || bytes[end] == b'.' {
            let accepted = valid_dns_label(&bytes[start..end]);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(label_segment(bytes@, start as int, end as int));
                assert forall|lo: int| #[trigger] label_segment(bytes@, lo, end as int)
                    implies lo == start by {
                    if lo < start {
                        assert(bytes@[start as int - 1] != b'.');
                    } else if start < lo {
                        assert(bytes@[lo - 1] != b'.');
                    }
                }
            }
            if !accepted {
                return false;
            }
            if end == len {
                return true;
            }
            start = end + 1;
        }
        end += 1;
    }
}
