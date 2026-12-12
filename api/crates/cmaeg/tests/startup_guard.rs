use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::{process::Stdio, time::Duration};
use tokio::process::Command;

const CANARY: &str = "startup-fixture-private";

fn gateway() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cmaeg"));
    command
        .env_clear()
        .env("KUBERNETES_SERVICE_HOST", "")
        .env("CMAEG_REPLICAS_ENABLED", "false")
        .env("CMAEG_LISTEN", "0.0.0.0:8090")
        .env("CMAEG_PUBLIC_URL", "http://127.0.0.1:8090")
        .env("CMAEG_CMA_BASE_URL", "http://127.0.0.1:1")
        .env("CMAEG_NYXID_BASE_URL", "http://127.0.0.1:1")
        .env(
            "CMAEG_MASTER_KEYS",
            format!("1:{}", STANDARD.encode([1_u8; 32])),
        )
        .env("CMAEG_CMA_SERVICE_TOKEN", CANARY)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn assert_refusal(command: &mut Command, reason: &str) {
    let output = tokio::time::timeout(Duration::from_secs(5), command.output())
        .await
        .expect("startup must fail before accessing external services")
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("cmaeg startup refused: {reason}\n")
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains(CANARY));
}

#[tokio::test]
async fn compiled_binary_refuses_uncoordinated_kubernetes_before_storage_setup() {
    for trace in ["false", "true"] {
        assert_refusal(
            gateway().env("RUST_LOG", "off").env("CMAEG_NYXID_TURN_TRACE_ENABLED", trace),
            "validate_replica_mode (CMAEG_REPLICAS_ENABLED=true is required for non-loopback Kubernetes listeners)",
        ).await;
    }
}

#[tokio::test]
async fn invalid_listener_reports_the_setting_without_echoing_its_value() {
    assert_refusal(
        gateway().env("CMAEG_LISTEN", CANARY),
        "configure gateway (CMAEG_LISTEN)",
    )
    .await;
}

#[tokio::test]
async fn database_client_configuration_refusal_hides_the_connection_string() {
    assert_refusal(
        gateway()
            .env_remove("KUBERNETES_SERVICE_HOST")
            .env("RUST_LOG", "off")
            .env("CMAEG_MONGODB_URI", CANARY)
            .env("CMAEG_MONGODB_DATABASE", "fixture")
            .env("CMAEG_NYXID_CLIENT_ID", "fixture")
            .env("CMAEG_NYXID_CLIENT_SECRET", CANARY),
        "parse CMAEG_MONGODB_URI",
    )
    .await;
}
