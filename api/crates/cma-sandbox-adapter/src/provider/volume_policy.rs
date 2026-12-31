#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("volume_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProviderClaimRefusal {
    Name,
    Allocation,
    Cleanup,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_claim_rule(
    name@, claim@, implicit_create, implicit_delete, result
)))]
pub fn provider_claim(
    name: &[u8],
    claim: &[u8],
    implicit_create: bool,
    implicit_delete: bool,
) -> Result<(), ProviderClaimRefusal> {
    if !provider_dns_label(name, 63) || !provider_dns_label(claim, 253) {
        Err(ProviderClaimRefusal::Name)
    } else if implicit_create {
        Err(ProviderClaimRefusal::Allocation)
    } else if implicit_delete {
        Err(ProviderClaimRefusal::Cleanup)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_dns_label_rule(name@, maximum, result)))]
pub fn provider_dns_label(name: &[u8], maximum: usize) -> bool {
    if name.is_empty()
        || name.len() > maximum
        || !name[0].is_ascii_alphanumeric()
        || !name[name.len() - 1].is_ascii_alphanumeric()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= name@.len(),
            forall |i: int| 0 <= i < index ==> dns_label_byte(#[trigger] name@[i]),
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if !matches!(name[index], b'a'..=b'z' | b'0'..=b'9' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires start <= index < path.len(),
    ensures provider_path_byte_rule(path@, start, index, result)
))]
pub fn provider_path_byte(path: &[u8], start: usize, index: usize) -> bool {
    let byte = path[index];
    if matches!(byte, 0..=31 | 127 | b'\\') {
        return false;
    }
    let next = index + 1;
    // Rust char::is_control uses Unicode Category Cc: https://doc.rust-lang.org/1.96.1/std/primitive.char.html#method.is_control
    if byte == 0xc2 && next < path.len() && matches!(path[next], 0x80..=0x9f) {
        return false;
    }
    let at_start = index == start || path[index - 1] == b'/';
    if byte == b'/' {
        return !at_start && next < path.len();
    }
    if byte == b'.' && at_start {
        if next == path.len() || path[next] == b'/' {
            return false;
        }
        if path[next] == b'.' && (next + 1 == path.len() || path[next + 1] == b'/') {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_mount_path_rule(path@, absolute, result)))]
pub fn provider_mount_path(path: &[u8], absolute: bool) -> bool {
    let start = if absolute {
        if path.is_empty() || path[0] != b'/' {
            return false;
        }
        1
    } else {
        0
    };
    if start == path.len() {
        return false;
    }
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start == if absolute { 1usize } else { 0usize },
            !absolute || path@[0] == b'/',
            start < path@.len(),
            start <= index <= path@.len(),
            forall |i: int| start as int <= i < index ==>
                #[trigger] valid_volume_path_byte(path@, start as int, i),
        decreases path@.len() - index,
    ))]
    while index < path.len() {
        if !provider_path_byte(path, start, index) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let witness = index as int;
                let offset = start as int;
                assert(offset == if absolute { 1int } else { 0int });
                assert(offset <= witness < path@.len());
                assert(!valid_volume_path_byte(path@, offset, witness));
                assert(!provider_path_segments_valid(path@, offset)) by {
                    if provider_path_segments_valid(path@, offset) {
                        assert(valid_volume_path_byte(path@, offset, witness));
                    }
                };
                if absolute {
                    assert(offset == 1);
                    assert(!provider_path_segments_valid(path@, 1));
                } else {
                    assert(offset == 0);
                    assert(!provider_path_segments_valid(path@, 0));
                }
                assert(!provider_mount_path_rule(path@, absolute, true));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mount_at_or_below_rule(path@, base@, result)))]
pub fn mount_at_or_below(path: &[u8], base: &[u8]) -> bool {
    if path.len() < base.len() || (path.len() > base.len() && path[base.len()] != b'/') {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= base@.len() <= path@.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] path@[i] == base@[i],
        decreases base@.len() - index,
    ))]
    while index < base.len() {
        if path[index] != base[index] {
            return false;
        }
        index += 1;
    }
    true
}
