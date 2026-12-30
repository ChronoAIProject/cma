use cma_runtime::filesystem_rules::*;
use PathPart::{Normal, Root};

#[test]
fn relative_filesystem_path_requires_only_normal_components_and_exact_text() {
    assert!(observed_relative_path_allowed("a/b", Some("a/b"), &[Normal(b"a"), Normal(b"b")]));
    assert!(!observed_relative_path_allowed("a/b", Some("a/b"), &[Root, Normal(b"a"), Normal(b"b")]));
    assert!(!observed_relative_path_allowed("../b", Some("../b"), &[PathPart::Parent, Normal(b"b")]));
    assert!(!observed_relative_path_allowed("a/b", Some("a/c"), &[Normal(b"a"), Normal(b"b")]));
    assert!(!observed_relative_path_allowed("a/b", None, &[Normal(b"a"), Normal(b"b")]));
}
