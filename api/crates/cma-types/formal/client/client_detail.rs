use cma_types::activity_detail::checked as detail;

verus! {
pub fn check_detail_key(s: &str) {
    let k = detail::detail_key(s);
    assert((k == Some(DetailKey::Runtime)) == (s@ == "runtime"@)); // checks reviewed as core_detail_key with check_detail_key in checks::details::detail_names_order_and_projection
    assert((k == Some(DetailKey::GatewayAuditWriter)) == (s@ == "gateway_audit_writer"@));
    if let Some(key) = k {
        let text = key.as_str();
        assert(text@ == s@);
    }
}

pub fn check_write(key: DetailKey, bytes: &[u8]) {
    let (k, n) = detail::write(key, bytes);
    assert(k == key && n <= bytes.len() && n <= 512); // checks replacement as core_write with check_write in checks::details::stored_detail_limits
    if bytes.len() <= 512 {
        assert(detail::boundary(bytes@, bytes.len() as int));
        assert(n == bytes.len());
    } else if bytes[512] < 128 || bytes[512] >= 192 {
        assert(detail::boundary(bytes@, 512));
        assert(n == 512);
    } else {
        assert(n < 512);
    }
}

pub fn check_find(keys: &[DetailKey], q: DetailKey) {
    let r = detail::find(keys, q);
    assert(r.is_some() == keys@.contains(q)) by { // checks found as core_find with check_find in checks::details::stored_detail_limits
        if let Some(i) = r { assert(keys@[i as int] == q); }
    }
}

pub fn check_load(bytes: &[u8]) {
    let padded = detail::load(" model", bytes);
    let good = detail::load("model", &[]);
    assert(padded is Warn); // checks stored_edit as core_load with check_load in checks::details::stored_detail_limits
    assert(good == detail::Load::Write(DetailKey::Model, 0));
}

pub fn check_emit() {
    let keys = [DetailKey::Model, DetailKey::HttpStatus];
    let a = detail::emit(&keys, 0);
    let b = detail::emit(&keys, 1);
    let c = detail::emit(&keys, 2);
    assert(a.is_some() && a->Some_0.0 == 0 && a->Some_0.1@ == "model"@); // checks next_entry as core_emit with check_emit in checks::details::detail_names_order_and_projection
    assert(b.is_some() && b->Some_0.0 == 1 && b->Some_0.1@ == "http_status"@);
    assert(c.is_none());
}

pub fn check_summary() {
    let keys = [DetailKey::RequestId, DetailKey::ScopeOwner, DetailKey::HttpStatus];
    let mask = detail::summary(&keys);
    assert(keys@[0] == DetailKey::RequestId && keys@[2] == DetailKey::HttpStatus);
    assert forall|i: int| 0 <= i < 3 implies
        keys@[i] == DetailKey::RequestId || keys@[i] == DetailKey::ScopeOwner ||
        keys@[i] == DetailKey::HttpStatus by {}
    assert(mask == 4259840); // checks request_fields as core_summary with check_summary in checks::details::detail_names_order_and_projection
}

pub fn check_selected() {
    let keep = detail::selected(4259840, DetailKey::HttpStatus);
    let drop = detail::selected(4259840, DetailKey::ScopeOwner);
    let channel = detail::selected(32768, DetailKey::ActivityChannel);
    let owner = detail::selected(32768, DetailKey::ScopeOwner);
    assert(4259840u32 / 4194304 % 2 == 1 && 4259840u32 / 2097152 % 2 == 0) by(compute);
    assert(32768u32 / 32768 % 2 == 1 && 32768u32 / 2097152 % 2 == 0) by(compute);
    assert(keep && !drop && channel && !owner); // checks mask_member as core_selected with check_selected in checks::details::detail_names_order_and_projection
}

pub fn detail_limits() {
    let ghost k = DetailKey::Runtime;
    let ghost last = DetailKey::GatewayAuditWriter;
    assert(detail::reviewed("runtime", Some(k)));
    assert(detail::reviewed("gateway_audit_writer", Some(last)));
    assert(detail::reviewed("runtime ", None));
    assert(detail::reviewed("MODEL", None));
    assert(detail::stored_edit(" unknown", seq![], detail::Load::Warn));
    assert(detail::stored_edit("runtime", seq![], detail::Load::Write(k, 0)));
    assert(detail::found(seq![k, last], k, Some(0)));
    assert(detail::found(seq![k, last], last, Some(1)));
    assert(detail::found(seq![k, last], DetailKey::Model, None));
    assert(detail::next_entry(seq![k,last], 0, Some((0,"runtime"))));
    assert(detail::next_entry(seq![k,last], 1, Some((1,"gateway_audit_writer"))));
    assert(detail::next_entry(seq![k,last], 2, None));
    assert(!detail::next_entry(seq![k,last], 1, None));
    assert(detail::request_fields(seq![], 0));
    assert(seq![DetailKey::ActivityChannel][0] == DetailKey::ActivityChannel);
    assert(seq![DetailKey::DurationMs][0] == DetailKey::DurationMs);
    assert(detail::request_fields(seq![DetailKey::ActivityChannel], 32768));
    assert(detail::request_fields(seq![DetailKey::ScopeOwner], 0));
    assert(detail::request_fields(seq![DetailKey::DurationMs], 8388608));
    assert(detail::mask_member(8388608,DetailKey::DurationMs,true)) by(compute);
    assert(detail::mask_member(8388608,DetailKey::GatewayAuditWriter,false)) by(compute);
}

pub fn truncation_limits() {
    let ghost a = Seq::new(513, |i: int| 65u8);
    let ghost b = a.update(511,195u8).update(512,169u8);
    let ghost k = DetailKey::Model;
    assert(a[512] == 65 && b[511] == 195 && b[512] == 169);
    assert(detail::replacement(k, a.take(512), (k,512)));
    assert(detail::replacement(k, a, (k,512)));
    assert(!detail::replacement(k, a, (k,513)));
    assert(detail::replacement(k, b, (k,511)));
    assert(!detail::replacement(k, b, (k,512)));
}
}

verus! {
// Connect the mask used by the wrapper to the reviewed fields for any map.
pub fn check_request_projection(keys: &[DetailKey], key: DetailKey) {
    let mask = detail::summary(keys);
    let included = detail::selected(mask, key);
    proof {
        let a15 = keys@.contains(DetailKey::ActivityChannel);
        let a16 = keys@.contains(DetailKey::RequestId);
        let a17 = keys@.contains(DetailKey::RequestMethod);
        let a18 = keys@.contains(DetailKey::RequestRoute);
        let a19 = keys@.contains(DetailKey::CredentialKind);
        let a20 = keys@.contains(DetailKey::ActorScope);
        let a22 = keys@.contains(DetailKey::HttpStatus);
        let a23 = keys@.contains(DetailKey::DurationMs);
        let weight = detail::detail_key_weight(key);
        assert(included == {
            ||| (weight == 32768 && a15)
            ||| (weight == 65536 && a16)
            ||| (weight == 131072 && a17)
            ||| (weight == 262144 && a18)
            ||| (weight == 524288 && a19)
            ||| (weight == 1048576 && a20)
            ||| (weight == 4194304 && a22)
            ||| (weight == 8388608 && a23)
        }) by(bit_vector)
            requires weight == 1 || weight == 2 || weight == 4 || weight == 8 || weight == 16
                || weight == 32 || weight == 64 || weight == 128 || weight == 256 || weight == 512
                || weight == 1024 || weight == 2048 || weight == 4096 || weight == 8192 || weight == 16384
                || weight == 32768 || weight == 65536 || weight == 131072 || weight == 262144
                || weight == 524288 || weight == 1048576 || weight == 2097152 || weight == 4194304
                || weight == 8388608 || weight == 16777216,
                included == ((mask / weight) % 2 == 1),
                mask == 0u32
                    + (if a15 { 32768u32 } else { 0u32 })
                    + (if a16 { 65536u32 } else { 0u32 })
                    + (if a17 { 131072u32 } else { 0u32 })
                    + (if a18 { 262144u32 } else { 0u32 })
                    + (if a19 { 524288u32 } else { 0u32 })
                    + (if a20 { 1048576u32 } else { 0u32 })
                    + (if a22 { 4194304u32 } else { 0u32 })
                    + (if a23 { 8388608u32 } else { 0u32 });
        assert(included == (keys@.contains(key) && {
            ||| key is ActivityChannel
            ||| key is RequestId
            ||| key is RequestMethod
            ||| key is RequestRoute
            ||| key is CredentialKind
            ||| key is ActorScope
            ||| key is HttpStatus
            ||| key is DurationMs
        }));
    }
}
}
