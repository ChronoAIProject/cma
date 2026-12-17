//! Only safe fixture metadata is written here. The parent owns log collection.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub struct Capture {
    path: PathBuf,
    metadata: Value,
}
impl Capture {
    #[allow(clippy::disallowed_methods, reason = "local test fixture environment")]
    pub fn new(dir: &Path, pid: u32, env: &[(&str, &str)]) -> Option<Self> {
        std::env::var_os("CMAEG_HOST_EVIDENCE")?;
        let value = |key| {
            env.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| *value)
        };
        let replicas: usize = value("CMAEG_HOST_REPLICAS")?.parse().unwrap();
        let ordinal: usize = value("CMAEG_HOST_ORDINAL")?.parse().unwrap();
        let enabled: bool = value("CMAEG_REPLICAS_ENABLED")?.parse().unwrap();
        let executable =
            std::env::var("CMAEG_HOST_APPLICATION_SHA256").expect("bound executable hash");
        let identity = format!(
            "{:x}",
            Sha256::digest(format!("{}:{pid}:{executable}", uuid::Uuid::new_v4()))
        );
        let capture = Self {
            path: dir.join("capture.json"),
            metadata: json!({
                "replicas": replicas, "enabled": enabled, "ordinal": ordinal,
                "process_sha256": identity, "executable_sha256": executable, "joined": false,
            }),
        };
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&capture.path)
            .expect("process metadata file");
        serde_json::to_writer(file, &capture.metadata).expect("process metadata write");
        Some(capture)
    }
    pub fn joined(&mut self) -> Result<(), &'static str> {
        self.metadata["joined"] = true.into();
        let pending = self.path.with_extension("pending");
        let file = std::fs::File::create(&pending).map_err(|_| "metadata_create")?;
        serde_json::to_writer(file, &self.metadata).map_err(|_| "metadata_write")?;
        std::fs::rename(pending, &self.path).map_err(|_| "metadata_rename")
    }
}

/// Export diagnostic records when the host collector supplies an evidence root.
pub struct Ledger(Option<std::sync::Mutex<std::fs::File>>);
impl Ledger {
    #[allow(clippy::disallowed_methods, reason = "local test fixture environment")]
    pub fn new(replicas: usize, enabled: bool) -> Self {
        let root = std::env::var_os("CMAEG_HOST_EVIDENCE").map(PathBuf::from);
        Self::in_directory(root.as_deref(), replicas, enabled)
    }
    fn in_directory(root: Option<&Path>, replicas: usize, enabled: bool) -> Self {
        let Some(root) = root else {
            return Self(None);
        };
        let path = root.join(format!("n{replicas}-{enabled}-ledger.jsonl"));
        Self(Some(std::sync::Mutex::new(
            std::fs::OpenOptions::new()
                .append(true)
                .create_new(true)
                .open(path)
                .expect("host ledger file"),
        )))
    }
    pub fn record(&self, value: Value) {
        let Some(file) = &self.0 else {
            return;
        };
        let mut file = file.lock().unwrap();
        serde_json::to_writer(&mut *file, &value).expect("host ledger record");
        writeln!(file).expect("host ledger newline");
        file.sync_data().expect("host ledger durable write");
    }
}

#[allow(clippy::disallowed_methods, reason = "local test fixture environment")]
pub fn verify_application() {
    if std::env::var_os("CMAEG_HOST_EVIDENCE").is_some() {
        let path = std::env::var_os("CMAEG_HOST_APPLICATION").expect("bound application required");
        assert_eq!(
            Path::new(&path),
            Path::new(env!("CARGO_BIN_EXE_cmaeg")),
            "compiled application path"
        );
    }
}

#[cfg(test)]
#[path = "replica_capture_tests.rs"]
mod tests;
