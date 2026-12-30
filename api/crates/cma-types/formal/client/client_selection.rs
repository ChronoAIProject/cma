use cma_types::operation_keys as keys;

verus! {
pub fn check_bucket(crc: u32) {
    let b = keys::bucket(crc);
    assert(0 <= b <= 1023 && crc == (crc / 1024) * 1024 + b); // checks shard as core_bucket with check_bucket in checks::operations::ingress_and_shards
}

pub fn check_ingress(owner: &[u8], route: &[u8]) {
    let which = keys::ingress(owner, route);
    assert((which is Legacy) == (!owner@.contains(58) && !route@.contains(58))); // checks scope_encoding as core_ingress with check_ingress in checks::operations::ingress_and_shards
}

pub fn check_workspace(i: u16) {
    let act = keys::workspace(i);
    assert(if i == 0 { act == keys::Action::Default } else { act == keys::Action::Profile(i) }); // checks bootstrap as core_workspace with check_workspace in checks::operations::generation_keys_and_debt_scope
}

pub fn check_prefix(bytes: &[u8; 64]) {
    let a = keys::prefix(bytes, keys::Name::Workspace);
    let b = keys::prefix(bytes, keys::Name::PoolClaim);
    assert(a.len() == 60 && b.len() == 48); // checks name_prefix as core_prefix with check_prefix in checks::operations::durable_names_and_status
    assert forall|i: int| 0 <= i < 60 implies a@[i] == bytes@[i] by {}
    assert forall|i: int| 0 <= i < 48 implies b@[i] == bytes@[i] by {}
}

pub fn check_frame(parts: &[&[u8]], i: usize) {
    let item = keys::frame(parts, i);
    match item {
        Some((b, text)) => {
            assert(i < parts.len() && text@ == parts@[i as int]@); // checks next_frame as core_frame with check_frame in checks::operations::ingress_and_shards
            let next = i + 1;
            assert(next <= parts.len());
            let n = text.len() as u64;
            assert(n == text.len());
            assert(b == [(n >> 56) as u8, (n >> 48) as u8, (n >> 40) as u8, (n >> 32) as u8,
                         (n >> 24) as u8, (n >> 16) as u8, (n >> 8) as u8, n as u8]);
            let ghost (a0,a1,a2,a3,a4,a5,a6,a7) = (b[0],b[1],b[2],b[3],b[4],b[5],b[6],b[7]);
            assert(n == (((a0 as u64) << 56) | ((a1 as u64) << 48) |
                         ((a2 as u64) << 40) | ((a3 as u64) << 32) |
                         ((a4 as u64) << 24) | ((a5 as u64) << 16) |
                         ((a6 as u64) << 8) | (a7 as u64))) by(bit_vector)
                requires a0 == (n >> 56) as u8, a1 == (n >> 48) as u8,
                         a2 == (n >> 40) as u8, a3 == (n >> 32) as u8,
                         a4 == (n >> 24) as u8, a5 == (n >> 16) as u8,
                         a6 == (n >> 8) as u8, a7 == n as u8;
        },
        None => assert(i >= parts.len()),
    }
}

pub fn selection_limits() {
    assert(keys::shard(0, 0) && keys::shard(1023, 1023));
    assert(keys::shard(1024, 0) && !keys::shard(1024, 1024));
    assert(keys::shard(4294967295, 1023));
    assert(keys::bootstrap(0, keys::Action::Default));
    assert(keys::bootstrap(1, keys::Action::Profile(1)));
    assert(!keys::bootstrap(1, keys::Action::Default));
    assert(keys::bootstrap(65535, keys::Action::Profile(65535)));
    let a: &[u8] = &[57u8];
    let b: &[u8] = &[58u8];
    let c: &[u8] = &[];
    assert(!a@.contains(58)) by { assert forall|i:int| 0 <= i < a.len() implies a@[i] != 58 by {} }
    assert(b@[0] == 58);
    assert(keys::scope_encoding(a, c, keys::Encoding::Legacy));
    assert(keys::scope_encoding(a, b, keys::Encoding::Framed));
    assert(!keys::scope_encoding(b, a, keys::Encoding::Legacy));
    let fields: &[&[u8]] = &[c, a];
    assert(keys::big_endian(0, [0,0,0,0,0,0,0,0])) by(compute);
    assert(keys::big_endian(1, [0,0,0,0,0,0,0,1])) by(compute);
    assert(keys::next_frame(fields, 0, Some(([0,0,0,0,0,0,0,0],c))));
    assert(keys::next_frame(fields, 1, Some(([0,0,0,0,0,0,0,1],a))));
    assert(keys::next_frame(fields, 2, None));
    assert(!keys::next_frame(fields, 1, None));
    assert((256u64 >> 8) as u8 == 1) by(bit_vector);
    assert((256u64 >> 16) as u8 == 0) by(bit_vector);
    assert((256u64 >> 24) as u8 == 0) by(bit_vector);
    assert((256u64 >> 32) as u8 == 0) by(bit_vector);
    assert((256u64 >> 40) as u8 == 0) by(bit_vector);
    assert((256u64 >> 48) as u8 == 0) by(bit_vector);
    assert((256u64 >> 56) as u8 == 0) by(bit_vector);
    assert(256u64 as u8 == 0) by(bit_vector);
    assert(keys::big_endian(256, [0,0,0,0,0,0,1,0]));
    let hex = [48u8; 64];
    let w = &hex[..60];
    let p = &hex[..48];
    assert(keys::name_prefix(&hex, keys::Name::Workspace, w));
    assert(keys::name_prefix(&hex, keys::Name::PoolClaim, p));
    assert(w.len() == 60 && p.len() == 48);
    assert(hex@.subrange(0,48).len() == 48);
    assert(!keys::name_prefix(&hex, keys::Name::PoolClaim, w));
}
}
