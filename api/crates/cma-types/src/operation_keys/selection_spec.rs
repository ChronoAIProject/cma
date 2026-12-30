verus! {
pub open spec fn shard(crc: u32, b: u16) -> bool {
    b < 1024 && b == crc % 1024
}

pub open spec fn scope_encoding(owner: &[u8], route: &[u8], e: Encoding) -> bool {
    (e is Framed) == (owner@.contains(58u8) || route@.contains(58u8))
}

pub open spec fn bootstrap(index: u16, a: Action) -> bool {
    &&& (a is Default) == (index == 0)
    &&& index != 0 ==> a == Action::Profile(index)
}

pub open spec fn name_prefix(hex: &[u8; 64], kind: Name, text: &[u8]) -> bool {
    text@ == hex@.subrange(0, if kind is Workspace { 60 } else { 48 })
}

// The eight bytes are the digits of a base-256 number, most significant first.
pub open spec fn framed_length(bytes: [u8; 8]) -> nat {
    let high = ((bytes[0] as nat * 256 + bytes[1] as nat) * 256 + bytes[2] as nat) * 256
        + bytes[3] as nat;
    (((high * 256 + bytes[4] as nat) * 256 + bytes[5] as nat) * 256 + bytes[6] as nat)
        * 256 + bytes[7] as nat
}

pub open spec fn next_frame(parts: &[&[u8]], i: usize, r: Option<([u8; 8], &[u8])>) -> bool {
    match r {
        None => i >= parts.len(),
        Some((b, bytes)) => {
            &&& i < parts.len() && i + 1 <= parts.len() <= usize::MAX
            &&& bytes@ == parts@[i as int]@
            &&& bytes.len() <= u64::MAX
            &&& framed_length(b) == bytes.len()
        },
    }
}
}
