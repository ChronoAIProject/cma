//! Keep billing authority in the existing application migration dispatch.

pub(super) use cma_usage::billing_authority_migration::command;

#[cfg(test)]
mod tests {
    use cma_usage::billing_migration_rules::BILLING_AUTHORITY_MIGRATION as ID;
    use serde_json::json;

    #[tokio::test]
    async fn plan_is_offline_and_never_authorizes_preparation_or_activation() {
        let args = |mode: &str| vec![mode.to_owned(), ID.to_owned()];
        let value = crate::store::migrations::command(&args("--migration-plan"))
            .await
            .unwrap();
        assert_eq!(value["writes"], false);
        assert_eq!(value["apply_available"], false);
        assert_eq!(value["activation_ready"], false);
        assert_eq!(value["new_collections"], json!([]));
        assert_eq!(value["new_indexes"], json!([]));
        assert_eq!(value["proposed_documents"].as_array().unwrap().len(), 2);
        assert!(value["activation_blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "all_role_membership_unavailable"));
        for mode in [
            "--migration-apply",
            "--migration-status",
            "--migration-preflight",
            "--print-migration-role",
        ] {
            assert_eq!(crate::store::migrations::command(&args(mode)).await.unwrap_err(),
                "billing authority foundation provides only --migration-plan; no apply or status capability");
        }
    }
}
