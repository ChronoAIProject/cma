use std::collections::BTreeMap;

use cma_sandbox_adapter::provider_metadata::{decode, encode, provider_metadata_label_rewrite};

#[test]
fn provider_metadata_policy_rejects_malformed_label_text() {
    let raw = format!("-{}", "A".repeat(42));
    let prefixed = format!("h.{raw}");
    let malformed = format!("h._{}!", "a".repeat(41));
    let undecorated = format!("{}9", "a".repeat(42));
    assert!(provider_metadata_label_rewrite(raw.as_bytes(), false));
    assert!(provider_metadata_label_rewrite(prefixed.as_bytes(), true));
    assert!(!provider_metadata_label_rewrite(raw.as_bytes(), true));
    assert!(!provider_metadata_label_rewrite(prefixed.as_bytes(), false));
    assert!(!provider_metadata_label_rewrite(malformed.as_bytes(), true));
    assert!(!provider_metadata_label_rewrite(undecorated.as_bytes(), false));

    let mut labels = BTreeMap::from([
        ("cma/home-identity".into(), raw.clone()),
        ("cma/spec-sha256".into(), malformed.clone()),
        ("cma/image-sha256".into(), undecorated.clone()),
        ("unrelated".into(), raw.clone()),
    ]);
    encode(&mut labels);
    assert_eq!(labels["cma/home-identity"], prefixed);
    decode(&mut labels);
    assert_eq!(labels["cma/home-identity"], raw);
    assert_eq!(labels["cma/spec-sha256"], malformed);
    assert_eq!(labels["cma/image-sha256"], undecorated);
    assert_eq!(labels["unrelated"], raw);
}
