use cma_core_store::legacy_sandbox::ordinary_credential_row;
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
