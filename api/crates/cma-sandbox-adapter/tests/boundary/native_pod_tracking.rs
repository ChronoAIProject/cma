#[test]
fn provider_tracking_hash_is_canonical_lowercase_with_leading_zeroes() {
    use cma_sandbox_adapter::pods::name_hash;

    assert_eq!(name_hash(""), "811c9dc5");
    assert_eq!(name_hash("hello"), "4f9f2cab");
    assert_eq!(name_hash("a"), "e40c292c");
    assert_eq!(name_hash("pod-516"), "00c129fd");
}
