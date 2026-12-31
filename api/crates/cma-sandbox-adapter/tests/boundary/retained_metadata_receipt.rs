use cma_sandbox_adapter::retained_metadata_receipt::allows_empty_receipt;

#[test]
fn foreign_metadata_receipt_requires_every_original_condition() {
    for kind in ["session_info_update", "usage_update"] {
        assert!(allows_empty_receipt("session/update", false, false, false, "active", "other", kind));
    }
    for (method, id, result, error, observed, kind) in [
        ("session/request_permission", false, false, false, "other", "usage_update"),
        ("session/update", true, false, false, "other", "usage_update"),
        ("session/update", false, true, false, "other", "usage_update"),
        ("session/update", false, false, true, "other", "usage_update"),
        ("session/update", false, false, false, "", "usage_update"),
        ("session/update", false, false, false, "active", "usage_update"),
        ("session/update", false, false, false, "other", "plan"),
    ] {
        assert!(!allows_empty_receipt(method, id, result, error, "active", observed, kind));
    }
}

#[test]
fn raw_retained_metadata_kind() {
    use cma_sandbox_adapter::retained_metadata_receipt::retained_metadata_kind_allowed;
    assert!(retained_metadata_kind_allowed("session_info_update"));
    assert!(retained_metadata_kind_allowed("usage_update"));
    assert!(!retained_metadata_kind_allowed("plan"));
    assert!(!retained_metadata_kind_allowed(""));
}
