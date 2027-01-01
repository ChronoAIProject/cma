use cma_sandbox_contract::ingress_budget::diagnostic_text::{
    add_text_bytes, format_within_capacity, measure, text_chunk_fits,
};

#[test]
fn diagnostic_count_and_capacity_keep_the_exact_boundary() {
    assert_eq!(add_text_bytes(usize::MAX - 3, 3), Some(usize::MAX));
    assert_eq!(add_text_bytes(usize::MAX - 3, 4), None);
    assert!(text_chunk_fits(5, 8, 3));
    assert!(!text_chunk_fits(5, 8, 4));
    assert!(!text_chunk_fits(9, 8, 0));

    let label = "café";
    let count = measure(format_args!("{label}: {}", 42)).unwrap();
    assert_eq!(count, 9);
    assert_eq!(
        format_within_capacity(format_args!("{label}: {}", 42), count).unwrap(),
        "café: 42",
    );
    assert!(format_within_capacity(format_args!("{label}: {}", 42), count - 1).is_err());
}
