use cma_operation_runner::fenced_timeout::remove_workspace_identity::{
    removal_suffix, scoped_removal_identity,
};
use cma_sandbox_domain::lease::RemovalIdentity;

#[test]
fn removal_identity_requires_the_exact_tag_and_positive_decimal() {
    assert_eq!(
        removal_suffix(b"workspace:wks_local", b"workspace:"),
        Some(&b"wks_local"[..])
    );
    assert_eq!(removal_suffix(b"workspace:wks_local", b"sandbox:"), None);
    assert!(matches!(
        scoped_removal_identity("wks_local", "workspace:wks_local:remove:1"),
        Some(RemovalIdentity::Revision(1))
    ));
    assert!(matches!(
        scoped_removal_identity(
            "wks_local",
            "workspace:wks_local:remove-after:18446744073709551615"
        ),
        Some(RemovalIdentity::PredecessorFence(u64::MAX))
    ));
    for raw in [
        "workspace:wks_local:remove:08",
        "workspace:wks_local:remove:+8",
        "workspace:wks_local:remove:0",
        "workspace:wks_local:remove:18446744073709551616",
        "workspace:wks_local:remove:8:1",
        "workspace:wks_foreign:remove:8",
    ] {
        assert!(scoped_removal_identity("wks_local", raw).is_none(), "{raw}");
    }
}
