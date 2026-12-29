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

// Byte zero holds the highest octet. Every subsequent byte is one
// position closer to the least significant octet.
pub open spec fn big_endian(n: u64, b: [u8; 8]) -> bool {
    forall|i: int| 0 <= i < 8 ==> #[trigger] b@[i] == (n >> (56 - i * 8) as u32) as u8
}

pub open spec fn next_frame(parts: &[&[u8]], i: usize, r: Option<([u8; 8], &[u8])>) -> bool {
    match r {
        None => i >= parts.len(),
        Some((b, bytes)) => {
            &&& i < parts.len() && i + 1 <= parts.len() <= usize::MAX
            &&& bytes@ == parts@[i as int]@
            &&& bytes.len() <= u64::MAX
            &&& big_endian(bytes.len() as u64, b)
        },
    }
}
}
