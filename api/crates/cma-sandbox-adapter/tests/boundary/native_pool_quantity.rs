use cma_sandbox_adapter::pool_quantity::{
    omitted_false_defaults, quantity_equal, quantity_field, quantity_prefix_end, quantity_scale,
};

#[test]
fn pool_quantity_admits_only_the_named_default_fields() {
    for name in [Some("cpu"), Some("memory"), Some("storage")] {
        assert!(quantity_field(name));
    }
    for name in [None, Some("image"), Some("CPU"), Some("quantity")] {
        assert!(!quantity_field(name));
    }
    for name in [
        "hostNetwork",
        "hostPID",
        "hostIPC",
        "shareProcessNamespace",
        "privileged",
        "readOnly",
    ] {
        assert!(omitted_false_defaults(name));
    }
    for name in ["automountServiceAccountToken", "hostPid", "image"] {
        assert!(!omitted_false_defaults(name));
    }
}

#[test]
fn pool_quantity_uses_exact_prefix_and_scales() {
    assert_eq!(quantity_prefix_end(b"-.1m"), 3);
    assert_eq!(quantity_prefix_end("3µ".as_bytes()), 1);
    assert_eq!(quantity_prefix_end(b"+20.5"), 5);
    assert_eq!(quantity_prefix_end(b"m30"), 0);
    for (suffix, scale) in [
        ("", (1, 1)),
        ("n", (1, 1_000_000_000)),
        ("u", (1, 1_000_000)),
        ("m", (1, 1_000)),
        ("k", (1_000, 1)),
        ("M", (1_000_000, 1)),
        ("G", (1_000_000_000, 1)),
        ("T", (1_000_000_000_000, 1)),
        ("P", (1_000_000_000_000_000, 1)),
        ("E", (1_000_000_000_000_000_000, 1)),
        ("Ki", (1 << 10, 1)),
        ("Mi", (1 << 20, 1)),
        ("Gi", (1 << 30, 1)),
        ("Ti", (1 << 40, 1)),
        ("Pi", (1 << 50, 1)),
        ("Ei", (1 << 60, 1)),
    ] {
        assert_eq!(quantity_scale(suffix), Some(scale));
    }
    for unsupported in ["mi", "K", "e3", "µ", " "] {
        assert_eq!(quantity_scale(unsupported), None);
    }
}

#[test]
fn pool_quantity_comparison_preserves_the_original_tolerance() {
    assert!(quantity_equal("1000m", "1"));
    assert!(quantity_equal("1024Mi", "1Gi"));
    assert!(quantity_equal("-1000m", "-1"));
    assert!(quantity_equal("0.000000000001", "0"));
    assert!(!quantity_equal("0.00000000000101", "0"));
    assert!(!quantity_equal("1025Mi", "1Gi"));
    assert!(!quantity_equal("1e3", "1000"));
    assert!(!quantity_equal("NaN", "NaN"));
    let overflow = "9".repeat(400);
    assert!(quantity_equal(&overflow, "1"));
    assert!(!quantity_equal(&overflow, &overflow));
}
