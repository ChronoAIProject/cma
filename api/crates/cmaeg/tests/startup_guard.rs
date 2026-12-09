use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::{process::Stdio, time::Duration};

#[tokio::test]
async fn compiled_binary_refuses_uncoordinated_kubernetes_before_storage_setup() {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_cmaeg"));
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
        .env("CMAEG_CMA_SERVICE_TOKEN", "startup-fixture")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(5), command.output())
        .await
        .expect("unsafe startup must fail before accessing external services")
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let logs = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        logs.contains("non-replica mode is refused on non-loopback listen addresses in Kubernetes clusters; CMAEG_REPLICAS_ENABLED=true is required"),
        "unexpected startup failure: {logs}",
    );
}
