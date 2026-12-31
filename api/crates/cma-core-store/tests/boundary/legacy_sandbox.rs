use cma_core_store::legacy_sandbox::{
    ordinary_credential_row, ordinary_sandbox_filter, rules::ordinary_retention_result,
};
use layer2_core::SandboxId;
use mongodb::bson::doc;

#[test]
fn ordinary_credentials_require_exact_identity_and_no_channel_keys() {
    let wanted = SandboxId("sandbox-a".into());
    let foreign = SandboxId("sandbox-b".into());
    assert!(ordinary_credential_row(&wanted, &wanted, &doc! {}));
    assert!(!ordinary_credential_row(&wanted, &foreign, &doc! {}));
    for key in [
        "channel_renewal",
        "channel_lifecycle_credential",
        "channel_mint_reconciliation",
    ] {
        assert!(!ordinary_credential_row(
            &wanted,
            &wanted,
            &doc! {key: null}
        ));
    }
}

#[test]
fn ordinary_lookup_uses_the_exact_sandbox_id() {
    let id = SandboxId("sbx_requested".into());
    assert_eq!(ordinary_sandbox_filter(&id), doc! {"_id": "sbx_requested"});
    let different = SandboxId("sbx_other".into());
    assert_eq!(
        ordinary_sandbox_filter(&different),
        doc! {"_id": "sbx_other"}
    );
}

#[test]
fn ordinary_credential_retention_refuses_retained_or_failed_lookup() {
    assert!(ordinary_retention_result(&Ok::<bool, u8>(false)));
    assert!(!ordinary_retention_result(&Ok::<bool, u8>(true)));
    assert!(!ordinary_retention_result(&Err::<bool, u8>(7)));
}
