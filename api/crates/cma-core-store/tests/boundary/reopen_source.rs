use std::collections::BTreeMap;

use cma_core_store::sandbox_storage::reopen_source::{
    rules::{reopen_lineage, ReopenLineage},
    source_digest,
};
use layer2_core::sandbox::store::SandboxStoreError;
use sha2::{Digest, Sha256};

#[test]
fn a_reopen_needs_the_exact_creation_row() {
    let judge = |first| reopen_lineage(first, "wks_own", "wkt_first");
    assert_eq!(judge(None), ReopenLineage::Missing);
    assert_eq!(
        judge(Some(Some(("wks_own", "wkt_first")))),
        ReopenLineage::Exact
    );
    for other in [
        None,
        Some(("wks_other", "wkt_first")),
        Some(("wks_own", "wkt_later")),
        Some(("wkt_first", "wks_own")),
        Some(("", "")),
    ] {
        assert_eq!(judge(Some(other)), ReopenLineage::Differs);
    }
}

#[test]
fn a_source_digest_covers_its_domain_and_its_encoding() {
    let expected = |encoded: &str| {
        let bytes = [
            &b"cma.retained-reopen.segmented-source.v1\0"[..],
            encoded.as_bytes(),
        ]
        .concat();
        Sha256::digest(bytes).to_vec()
    };
    let digest = source_digest(&("head", [1, 2], "projection")).unwrap();
    assert_eq!(digest, expected(r#"["head",[1,2],"projection"]"#));
    assert_ne!(
        digest,
        source_digest(&("head", [1, 3], "projection")).unwrap()
    );
    // JSON has no object keys of this type.
    let refused = source_digest(&BTreeMap::from([((1_u8, 2_u8), 3_u8)]));
    let Err(SandboxStoreError::Corrupt(text)) = refused else {
        panic!("expected a corrupt source, got {refused:?}");
    };
    assert_eq!(text, "retained source cannot be encoded");
}
