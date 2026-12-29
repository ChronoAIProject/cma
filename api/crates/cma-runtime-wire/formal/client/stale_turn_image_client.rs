use cma_runtime_wire::stale_turn::digest_entry;

verus! {

pub fn check_image_digest_entry(entry: &str) {
    let actual = digest_entry(entry);
    let ghost bytes = entry.spec_bytes();
    let ghost invalid_digit = exists |i: int| 7 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        byte < b'0' || b'9' < byte < b'a' || b'f' < byte
    };
    let ghost expected = bytes.len() == 71 && !invalid_digit
        && bytes[0] == 115 && bytes[1] == 104 && bytes[2] == 97 && bytes[3] == 50
        && bytes[4] == 53 && bytes[5] == 54 && bytes[6] == 58;
    assert(actual == expected); // checks image_digest_entry_rule with check_image_digest_entry in ledger_hex::ledger_hex_runtime_image_lists_check_each_digest
}

}
