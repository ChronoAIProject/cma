use cma_runtime_wire::runtime_ledger_maintenance::{
    ledger_hex_for_verus, ledger_hex_rule, ledger_hex_sha256_rule, valid_sha256,
};

verus! {

pub fn check_ledger_receipt_digests(valid: &str, invalid: &str)
    requires ledger_hex_sha256_rule(valid.spec_bytes()), !ledger_hex_sha256_rule(invalid.spec_bytes()),
{
    use cma_runtime_wire::runtime_ledger_maintenance::ledger_receipt_digests_valid;
    let empty = ledger_receipt_digests_valid(&[]);
    let one = ledger_receipt_digests_valid(&[Some(valid)]);
    let several = ledger_receipt_digests_valid(&[Some(valid), None, Some(valid)]);
    let tail = ledger_receipt_digests_valid(&[Some(valid), None, Some(invalid)]);
    let head = ledger_receipt_digests_valid(&[Some(invalid), None, Some(valid)]);
    assert(empty && one && several && !tail && !head); // checks ledger_receipt_digests_rule with check_ledger_receipt_digests in ledger_hex::ledger_receipt_lists_validate_every_present_digest
}

pub fn check_dns_label_list(valid: &str, invalid: &str)
    requires
        cma_runtime_wire::agent_sandbox::model::dns_label_rule(valid.spec_bytes()),
        !cma_runtime_wire::agent_sandbox::model::dns_label_rule(invalid.spec_bytes()),
{
    use cma_runtime_wire::agent_sandbox::model::dns_label_list;
    let empty = dns_label_list(&[]);
    let one = dns_label_list(&[valid]);
    let several = dns_label_list(&[valid, valid, valid]);
    let tail = dns_label_list(&[valid, valid, invalid]);
    let head = dns_label_list(&[invalid, valid, valid]);
    assert(empty && one && several && !tail && !head); // checks dns_label_list_rule with check_dns_label_list in ledger_hex::native_home_identifier_list_validates_all_labels
}

spec fn ledger_hex_has_forbidden_byte(text: Seq<u8>) -> bool {
    exists |i: int| 0 <= i < text.len()
        && (#[trigger] text[i] < b'0' || (b'9' < text[i] < b'a') || text[i] > b'f')
}

pub fn check_ledger_hex(value: &str, size: usize) {
    let accepted = ledger_hex_for_verus(value, size);
    let ghost text = value.spec_bytes();
    assert(accepted == (text.len() == size && !ledger_hex_has_forbidden_byte(text))); // checks ledger_hex_rule with check_ledger_hex in ledger_hex::ledger_hex_boot_id_keeps_exact_byte_grammar
}

pub fn check_ledger_hex_sha256(value: &str) {
    let accepted = valid_sha256(value);
    let ghost text = value.spec_bytes();
    assert(accepted == (text.len() == 64 && !ledger_hex_has_forbidden_byte(text))); // checks ledger_hex_sha256_rule with check_ledger_hex_sha256 in ledger_hex::ledger_hex_sha256_keeps_exact_byte_grammar
}

proof fn ledger_hex_width_literals() {
    assert(ledger_hex_rule(seq![], 0));
    assert(!ledger_hex_rule(seq![], 1));
    {
        let bytes = seq![b'0'];
        assert(bytes[0] == b'0');
        assert(!ledger_hex_rule(bytes, 0));
    }
    assert(ledger_hex_rule(seq![b'0'], 1));
    assert(ledger_hex_rule(seq![b'9', b'a', b'f'], 3));
    {
        let bytes = seq![b'9', b'a', b'f'];
        assert(bytes[0] == b'9');
        assert(!ledger_hex_rule(bytes, 2));
    }
    {
        let bytes = seq![b'9', b'a', b'f'];
        assert(bytes[0] == b'9');
        assert(!ledger_hex_rule(bytes, 4));
    }

    let boot = Seq::new(32, |_: int| b'9');
    assert(ledger_hex_rule(boot, 32));
    assert(!ledger_hex_rule(boot.drop_last(), 32));
    assert(!ledger_hex_rule(boot.push(b'0'), 32));
    assert(!ledger_hex_sha256_rule(boot));
    let bad_start = boot.update(0, b'/');
    assert(bad_start[0] == b'/');
    assert(!ledger_hex_rule(bad_start, 32));
    let bad_end = boot.update(31, b'g');
    assert(bad_end[31] == b'g');
    assert(!ledger_hex_rule(bad_end, 32));
}

proof fn ledger_hex_alphabet_literals() {
    assert(ledger_hex_rule(seq![b'0', b'9', b'a', b'f'], 4));
    {
        let bytes = seq![b'/'];
        assert(bytes[0] == b'/');
        assert(!ledger_hex_rule(bytes, 1));
    }
    {
        let bytes = seq![b':'];
        assert(bytes[0] == b':');
        assert(!ledger_hex_rule(bytes, 1));
    }
    {
        let bytes = seq![b'`'];
        assert(bytes[0] == b'`');
        assert(!ledger_hex_rule(bytes, 1));
    }
    {
        let bytes = seq![b'g'];
        assert(bytes[0] == b'g');
        assert(!ledger_hex_rule(bytes, 1));
    }
    {
        let bytes = seq![b'A'];
        assert(bytes[0] == b'A');
        assert(!ledger_hex_rule(bytes, 1));
    }
    {
        let bytes = seq![b'F'];
        assert(bytes[0] == b'F');
        assert(!ledger_hex_rule(bytes, 1));
    }
    {
        let bytes = seq![0u8];
        assert(bytes[0] == 0u8);
        assert(!ledger_hex_rule(bytes, 1));
    }
    {
        let bytes = seq![127u8];
        assert(bytes[0] == 127u8);
        assert(!ledger_hex_rule(bytes, 1));
    }
    {
        let bytes = seq![0xc3u8, 0xa9u8];
        assert(bytes[0] == 0xc3u8);
        assert(!ledger_hex_rule(bytes, 2));
    }
    {
        let bytes = seq![0xf0u8, 0x9fu8, 0x98u8, 0x80u8];
        assert(bytes[0] == 0xf0u8);
        assert(!ledger_hex_rule(bytes, 4));
    }
}

proof fn ledger_hex_sha256_literals() {
    let digest = Seq::new(64, |_: int| b'a');
    assert(ledger_hex_sha256_rule(digest));
    assert(ledger_hex_sha256_rule(digest.update(0, b'0').update(63, b'f')));
    assert(!ledger_hex_sha256_rule(digest.drop_last()));
    assert(!ledger_hex_sha256_rule(digest.push(b'9')));
    assert(!ledger_hex_sha256_rule(seq![]));

    let uppercase = digest.update(0, b'A');
    assert(uppercase[0] == b'A');
    assert(!ledger_hex_sha256_rule(uppercase));
    let middle = digest.update(32, b':');
    assert(middle[32] == b':');
    assert(!ledger_hex_sha256_rule(middle));
    let end = digest.update(63, b'g');
    assert(end[63] == b'g');
    assert(!ledger_hex_sha256_rule(end));
    let utf8 = digest.update(62, 0xc3u8).update(63, 0xa9u8);
    assert(utf8[62] == 0xc3u8);
    assert(!ledger_hex_sha256_rule(utf8));
}

}
