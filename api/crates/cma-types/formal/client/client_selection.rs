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
            assert(i < parts.len() && text@ == parts@[i as int]@);
            let next = i + 1;
            assert(next <= parts.len());
            let ghost expected = 72057594037927936nat * b@[0] + 281474976710656nat * b@[1]
                + 1099511627776nat * b@[2] + 4294967296nat * b@[3]
                + 16777216nat * b@[4] + 65536nat * b@[5] + 256nat * b@[6] + b@[7];
            assert(text.len() == expected); // checks next_frame as core_frame with check_frame in checks::operations::ingress_and_shards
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
    let first = keys::frame(fields, 0);
    let second = keys::frame(fields, 1);
    let end = keys::frame(fields, 2);
    assert(first.is_some() && second.is_some() && end.is_none());
    let ghost empty = first->Some_0.0;
    let ghost one = second->Some_0.0;

    assert(empty@[7] == 0 && one@[7] == 1);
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
