use cma_usage::billing_migration_rules::{billing_migration_command, BillingMigrationCommand};

#[test]
fn only_the_exact_offline_plan_is_available() {
    let id = "am-billing-authority-v1";
    let classify = |arguments: &[&str]| {
        let arguments: Vec<String> = arguments.iter().map(|arg| (*arg).into()).collect();
        billing_migration_command(&arguments)
    };
    assert_eq!(classify(&[]), BillingMigrationCommand::Unclaimed);
    assert_eq!(
        classify(&["--migration-plan", "other"]),
        BillingMigrationCommand::Unclaimed
    );
    assert_eq!(
        classify(&["--migration-plan", id]),
        BillingMigrationCommand::Plan
    );
    for arguments in [
        vec![id],
        vec![id, "--migration-plan"],
        vec!["--migration-plan", id, "extra"],
        vec!["--migration-apply", id],
        vec!["--migration-status", id],
    ] {
        assert_eq!(classify(&arguments), BillingMigrationCommand::Refused);
    }
}

#[cfg(feature = "reporting")]
#[test]
fn offline_plan_keeps_v1_identity_and_fixed_proposal() {
    use cma_usage::billing_authority_migration::command;
    use serde_json::json;

    let id = "am-billing-authority-v1";
    let value = command(&["--migration-plan".into(), id.into()])
        .unwrap()
        .unwrap();
    assert_eq!(value["migration"], id);
    assert_eq!(
        value["checksum"],
        "d2da3724817b78d23650a856d3999fd0eaa49aacfa6ebf742f0d86ed5423d0d4"
    );
    assert_eq!(value["mode"], "plan_only");
    assert_eq!(value["writes"], false);
    assert_eq!(value["apply_available"], false);
    assert_eq!(value["activation_ready"], false);
    assert_eq!(
        value["startup"],
        json!({"ddl":false,"backfill":false,"authority_writes":false})
    );
    assert_eq!(value["new_collections"], json!([]));
    assert_eq!(value["new_indexes"], json!([]));
    let proposed = value["proposed_documents"].as_array().unwrap();
    assert_eq!(proposed.len(), 2);
    assert_eq!(proposed[0]["_id"], "billing-authority-floor-v1");
    assert_eq!(proposed[0]["minimum_reader"], 1);
    assert_eq!(proposed[1]["_id"], "billing-authority-state-v1");
    assert_eq!(proposed[1]["mode"], "legacy");
    assert_eq!(proposed[1]["epoch"], 0);
    assert_eq!(
        value["reader_compatibility"],
        "both absent or supported prepared legacy epoch zero only"
    );
    for mode in [
        "--migration-apply",
        "--migration-status",
        "--migration-preflight",
        "--print-migration-role",
    ] {
        assert_eq!(
            command(&[mode.into(), id.into()]),
            Some(Err("billing authority foundation provides only --migration-plan; no apply or status capability"))
        );
    }
    assert!(command(&["--migration-plan".into(), "other".into()]).is_none());
}
