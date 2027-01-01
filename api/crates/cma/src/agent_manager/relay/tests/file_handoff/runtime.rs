use layer3_adapter::*;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Notify};

pub(super) const FILE_NAME: &str = "handoff.txt";
pub(super) const FILE_PATH: &str = "cma/handoff.txt";
pub(super) const FILE_BYTES: &[u8] = b"fixture file survives owner handoff\n";
pub(super) const WEB_PREVIEW_BYTES: u64 = 1024 * 1024;
// Model the receipt returned by a separate runtime. Do not charge the AM
// worker threads for hashing and encoding 100 copies of the same file.
pub(super) static WEB_PREVIEW: std::sync::LazyLock<AgentFileReadReceipt> =
    std::sync::LazyLock::new(|| {
        use base64::Engine as _;
        let bytes = vec![0xa5; WEB_PREVIEW_BYTES as usize];
        AgentFileReadReceipt {
            path: FILE_PATH.into(),
            size_bytes: WEB_PREVIEW_BYTES,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            content_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        }
    });
pub(super) const HANDLE: &str = "file-handoff-runtime";
pub(super) const SANDBOX: &str = "sbx_file_handoff";

#[derive(Default)]
pub(super) struct Files {
    pub reads: AtomicUsize,
    pub unavailable: AtomicBool,
    pub pause_next: AtomicBool,
    pub entered: Notify,
    pub resume: Notify,
    pub held_bulk: Mutex<Option<Arc<tokio::sync::Semaphore>>>,
    pub writes: AtomicUsize,
    pub lose_write_ack: AtomicBool,
    contents: Option<Arc<Mutex<Vec<u8>>>>,
}

impl Files {
    pub(super) fn with_write_contents(contents: Option<Arc<Mutex<Vec<u8>>>>) -> Self {
        Self {
            contents,
            ..Self::default()
        }
    }

    fn check(
        &self,
        handle: &RuntimeHandle,
        sandbox: &str,
        generation: u64,
        boot: &str,
    ) -> Result<()> {
        assert_eq!(handle.as_str(), HANDLE);
        assert_eq!(sandbox, SANDBOX);
        assert_eq!(generation, 1);
        assert_eq!(boot, "a".repeat(32));
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.unavailable.load(Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture runtime unavailable".into(),
            ));
        }
        Ok(())
    }
}

pub(super) fn digest() -> String {
    format!("{:x}", Sha256::digest(FILE_BYTES))
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for Files {
    async fn list_agent_files(
        &self,
        handle: &RuntimeHandle,
        request: &AgentFileListRequest,
    ) -> Result<AgentFileListReceipt> {
        self.check(
            handle,
            &request.sandbox_id,
            request.runtime_generation,
            &request.boot_id,
        )?;
        assert_eq!(request.path, "cma");
        assert!(request.owner_access);
        Ok(AgentFileListReceipt {
            path: request.path.clone(),
            entries: vec![AgentFileEntry {
                path: FILE_PATH.into(),
                name: FILE_NAME.into(),
                kind: AgentFileKind::File,
                size_bytes: FILE_BYTES.len() as u64,
                sha256: Some(digest()),
                hidden: false,
            }],
        })
    }

    async fn read_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &AgentFileReadRequest,
    ) -> Result<AgentFileReadReceipt> {
        use base64::Engine as _;
        self.check(
            handle,
            &request.sandbox_id,
            request.runtime_generation,
            &request.boot_id,
        )?;
        assert_eq!(request.path, FILE_PATH);
        assert!(request.owner_access);
        assert!(request.max_bytes >= FILE_BYTES.len() as u64);
        let held = self.held_bulk.lock().unwrap().clone();
        if let Some(gate) = held {
            if request.max_bytes > WEB_PREVIEW_BYTES {
                gate.acquire().await.unwrap().forget();
            } else {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                if request.max_bytes == WEB_PREVIEW_BYTES {
                    return Ok(WEB_PREVIEW.clone());
                }
            }
        }
        if self.pause_next.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        let contents = self.contents.as_ref().map_or_else(
            || FILE_BYTES.to_vec(),
            |contents| contents.lock().unwrap().clone(),
        );
        Ok(AgentFileReadReceipt {
            path: request.path.clone(),
            size_bytes: contents.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&contents)),
            content_base64: base64::engine::general_purpose::STANDARD.encode(&contents),
        })
    }

    async fn write_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &AgentFileWriteRequest,
    ) -> Result<AgentFileWriteReceipt> {
        self.check(
            handle,
            &request.sandbox_id,
            request.runtime_generation,
            &request.boot_id,
        )?;
        assert!(!request.directory);
        assert_eq!(request.path, FILE_PATH);
        self.writes.fetch_add(1, Ordering::SeqCst);
        let mut stored = self
            .contents
            .as_ref()
            .expect("fixture write support")
            .lock()
            .unwrap();
        let original = format!("{:x}", Sha256::digest(&*stored));
        if request.expected_sha256.as_ref() != Some(&original) {
            return Err(AdapterError::Rejected("file changed".into()));
        }
        *stored = request.content()?;
        if self.lose_write_ack.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost write acknowledgement".into(),
            ));
        }
        Ok(AgentFileWriteReceipt {
            path: request.path.clone(),
            size_bytes: stored.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&*stored)),
        })
    }

    fn capabilities(&self) -> AdapterCapabilities {
        panic!("file fixture cannot execute runtime mutations")
    }
    async fn provision(&self, _spec: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("file fixture cannot execute runtime mutations")
    }
    async fn reconnect_agent(
        &self,
        _handle: &RuntimeHandle,
        _authority_fence: u64,
        _request: &AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _conversation_id: &str,
        _updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("file fixture cannot execute runtime mutations")
    }
    async fn resources(&self, _handle: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("file fixture cannot execute runtime mutations")
    }
    async fn teardown(&self, _handle: &RuntimeHandle) -> Result<()> {
        panic!("file fixture cannot execute runtime mutations")
    }
}
