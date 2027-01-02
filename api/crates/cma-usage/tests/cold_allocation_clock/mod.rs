use cma_usage::cold_allocation_clock::logged_micros;

#[test]
fn logs_microseconds_with_the_original_width() {
    assert_eq!(logged_micros(0), 0);
    assert_eq!(logged_micros(u64::MAX.into()), u64::MAX);
    assert_eq!(logged_micros(18_446_744_073_709_551_616), 0);
    assert_eq!(logged_micros(18_446_744_073_709_551_617), 1);
    assert_eq!(logged_micros(u128::MAX), u64::MAX);
}
