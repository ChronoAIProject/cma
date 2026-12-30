use cma_runtime_wire::stale_turn::digest_entry;
use cma_runtime_wire::stale_turn as image_wire;

verus! {

pub fn check_image_digest_entry(entry: &str) {
    let actual = digest_entry(entry.as_bytes());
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

pub fn check_image_bytes(left: &[u8], right: &[u8]) {
    let actual = image_wire::same_bytes(left, right);
    let ghost differs = exists |i: int| 0 <= i < left@.len() && i < right@.len()
        && #[trigger] left@[i] != right@[i];
    proof! {
        if left@.len() == right@.len() && !differs {
            assert(left@ =~= right@);
        }
    }
    assert(actual == (left@.len() == right@.len() && !differs)); // checks image_bytes_equal with check_image_bytes in ledger_hex::runtime_image_qualification_uses_exact_fields_and_the_last_at_sign
}

pub fn check_image_field_matches(field: &[u8], check: &image_wire::FieldMatch<'_>) {
    let actual = image_wire::field_matches(field, check);
    let ghost expected = match check {
        image_wire::FieldMatch::Exact(target) => field@ == target@,
        image_wire::FieldMatch::Invalid => !image_wire::image_digest_entry_rule(field@),
    };
    assert(actual == expected); // checks image_field_matches with check_image_field_matches in ledger_hex::runtime_image_qualification_uses_exact_fields_and_the_last_at_sign
}

pub fn check_image_fields(fields: &[u8], target: &[u8]) {
    let actual = image_wire::contains_image_field(fields, image_wire::FieldMatch::Exact(target));
    let ghost matching = exists |lo: int, hi: int| #[trigger] image_wire::image_field(fields@, lo, hi)
        && fields@.subrange(lo, hi) == target@;
    assert(actual == matching); // checks contains_image_field_rule with check_image_fields in ledger_hex::runtime_image_qualification_uses_exact_fields_and_the_last_at_sign
}

pub fn check_image_suffix(observed: &[u8]) {
    let start = image_wire::digest_suffix_start(observed);
    assert(start <= observed@.len() && (start == 0 || observed@[start - 1] == 64) && !exists |i: int| start <= i < observed@.len() && #[trigger] observed@[i] == 64); // checks image_digest_suffix_start with check_image_suffix in ledger_hex::runtime_image_qualification_uses_exact_fields_and_the_last_at_sign
}

pub fn check_image_list(images: &str) {
    let actual = image_wire::valid_image_digests(images);
    let ghost bytes = images.spec_bytes();
    let ghost malformed = exists |lo: int, hi: int| #[trigger] image_wire::image_field(bytes, lo, hi)
        && !image_wire::image_digest_entry_rule(bytes.subrange(lo, hi));
    assert(actual == !malformed); // checks valid_image_digests_rule with check_image_list in ledger_hex::ledger_hex_runtime_image_lists_check_each_digest
}

pub fn check_qualified_image(images: &str, observed: &str) {
    let actual = image_wire::image_is_qualified(images, observed);
    let start = image_wire::digest_suffix_start(observed.as_bytes());
    let ghost fields = images.spec_bytes();
    let ghost observed = observed.spec_bytes();
    let ghost suffix = observed.subrange(start as int, observed.len() as int);
    assert(actual == (exists |lo: int, hi: int| #[trigger] image_wire::image_field(fields, lo, hi) && fields.subrange(lo, hi) == suffix)); // checks image_qualification_rule with check_qualified_image in ledger_hex::runtime_image_qualification_uses_exact_fields_and_the_last_at_sign
}

}
