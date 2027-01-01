use cma_runtime_wire::{
    agent_filesystem::*,
    browser::{BrowserOperation, BrowserRequest},
    browser_control::{BrowserControlCommand, BrowserControlRequest},
    home_volume::{HomeVolumeMode, HomeVolumePolicy},
    runtime_status::RuntimeStatus,
    wire::{RequestFrame, ResponseFrame},
    AgentSlot,
};
use cma_sandbox_adapter::hosted_files::{self as files, Access, FileState};
use cma_sandbox_contract::error::{AdapterError, Result};
use std::sync::Mutex;

struct State {
    home: Option<HomeVolumePolicy>,
}

impl FileState for State {
    type Home = HomeVolumePolicy;

    fn identity(&self) -> (&str, u64) {
        ("sandbox", 7)
    }
    fn home(&self) -> Option<&Self::Home> {
        self.home.as_ref()
    }
    fn policy(home: &Self::Home) -> &HomeVolumePolicy {
        home
    }
}

struct Fixture {
    home: Option<HomeVolumeMode>,
    boot: String,
    bound: bool,
    calls: Mutex<Vec<&'static str>>,
}

impl Fixture {
    fn new(home: Option<HomeVolumeMode>, boot: &str) -> Self {
        Self {
            home,
            boot: boot.into(),
            bound: false,
            calls: Mutex::new(Vec::new()),
        }
    }

    fn status_value(&self) -> RuntimeStatus {
        serde_json::from_value(serde_json::json!({
            "sandbox_id":"sandbox", "generation":7, "home_identity":"a".repeat(43),
            "boot_id":self.boot, "installation_ready":true, "credential_ready":true,
            "restore_pending":false,"agent_processes":0,"agent_filesystem":true,"agent_browser":true
        }))
        .unwrap()
    }

    fn calls(&self, expected: &[&str]) {
        assert_eq!(std::mem::take(&mut *self.calls.lock().unwrap()), expected);
    }
}

fn receipt() -> AgentFileReadReceipt {
    AgentFileReadReceipt {
        path: "file".into(),
        size_bytes: 0,
        sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into(),
        content_base64: String::new(),
    }
}

impl Access for Fixture {
    type State = State;
    type Error = AdapterError;

    async fn known(&self) -> Result<State> {
        self.calls.lock().unwrap().push("known");
        Ok(State {
            home: self.home.map(|mode| HomeVolumePolicy {
                mode,
                storage_class: "fixture".into(),
                capacity_gib: 4,
                template_name: "template".into(),
                template_generation: "generation".into(),
            }),
        })
    }
    async fn status(&self) -> Result<RuntimeStatus> {
        self.calls.lock().unwrap().push("status");
        Ok(self.status_value())
    }
    async fn exchange(&self, _frame: RequestFrame) -> Result<ResponseFrame> {
        panic!("a refused operation must not dispatch");
    }
    async fn read_bound(
        &self,
        home: &HomeVolumePolicy,
        request: &AgentFileReadRequest,
    ) -> Result<Option<AgentFileReadReceipt>> {
        assert_eq!(home.mode, HomeVolumeMode::NativeVctFullHomeV2);
        assert_eq!(request.path, "file");
        self.calls.lock().unwrap().push("bound");
        Ok(self.bound.then(receipt))
    }
    async fn read_status(&self) -> Result<RuntimeStatus> {
        self.calls.lock().unwrap().push("read-status");
        Ok(self.status_value())
    }
    async fn read_exchange(&self, frame: RequestFrame) -> Result<ResponseFrame> {
        let RequestFrame::ReadAgentFile(request) = frame else {
            panic!("read must keep its operation");
        };
        assert_eq!(request.path, "file");
        self.calls.lock().unwrap().push("read-exchange");
        Ok(ResponseFrame::ReadAgentFile(receipt()))
    }
    async fn check_content(&self, actual: &AgentFileReadReceipt) -> Result<()> {
        self.calls.lock().unwrap().push("content");
        actual.content()?;
        Ok(())
    }
}

fn read(boot: &str, generation: u64) -> AgentFileReadRequest {
    AgentFileReadRequest {
        owner_access: false,
        protected_paths: vec![],
        sandbox_id: "sandbox".into(),
        runtime_generation: generation,
        boot_id: boot.into(),
        home_identity: None,
        path: "file".into(),
        max_bytes: 64,
    }
}
fn list(boot: &str, generation: u64) -> AgentFileListRequest {
    AgentFileListRequest {
        owner_access: false,
        protected_paths: vec![],
        sandbox_id: "sandbox".into(),
        runtime_generation: generation,
        boot_id: boot.into(),
        path: "file".into(),
    }
}
fn browser(boot: &str, generation: u64) -> BrowserRequest {
    BrowserRequest {
        sandbox_id: "sandbox".into(),
        runtime_generation: generation,
        boot_id: boot.into(),
        agent_id: AgentSlot::new("agent"),
        operation: BrowserOperation::Status,
        observer: None,
        context_id: None,
    }
}

#[tokio::test]
async fn identity_checks_the_retained_generation() {
    let boot = "a".repeat(32);
    let fixture = Fixture::new(Some(HomeVolumeMode::NativeVctFullHomeV2), &boot);
    let expected = Some(AdapterError::Rejected(
        "filesystem request does not name this runtime".into(),
    ));
    assert_eq!(
        files::read_file(&fixture, &read(&boot, 6)).await.err(),
        expected
    );
    fixture.calls(&["known"]);
    assert_eq!(
        files::list_files(&fixture, &list(&boot, 6)).await.err(),
        expected
    );
    fixture.calls(&["known", "status"]);
    assert_eq!(
        files::browser(&fixture, &browser(&boot, 6)).await.err(),
        expected
    );
    fixture.calls(&["known"]);
}

#[tokio::test]
async fn stale_boot_cannot_use_files() {
    let boot = "a".repeat(32);
    let fixture = Fixture::new(Some(HomeVolumeMode::NativeVctFullHomeV2), &"b".repeat(32));
    let expected = Some(AdapterError::Rejected(
        "runtime is not ready for filesystem access".into(),
    ));
    let expected_browser = Some(AdapterError::Rejected(
        "browser runtime identity changed".into(),
    ));
    let write = AgentFileWriteRequest {
        owner_access: false,
        protected_paths: vec![],
        sandbox_id: "sandbox".into(),
        runtime_generation: 7,
        boot_id: boot.clone(),
        path: "file".into(),
        expected_sha256: None,
        content_base64: String::new(),
        directory: false,
    };
    let delete = AgentFileDeleteRequest {
        owner_access: false,
        protected_paths: vec![],
        sandbox_id: "sandbox".into(),
        runtime_generation: 7,
        boot_id: boot.clone(),
        path: "file".into(),
        recursive: false,
    };
    let rename = AgentFileRenameRequest {
        owner_access: false,
        protected_paths: vec![],
        sandbox_id: "sandbox".into(),
        runtime_generation: 7,
        boot_id: boot.clone(),
        path: "file".into(),
        new_path: "renamed".into(),
    };
    let control = BrowserControlRequest {
        sandbox_id: "sandbox".into(),
        runtime_generation: 7,
        boot_id: boot.clone(),
        agent_id: AgentSlot::new("agent"),
        context_id: None,
        actor: "owner".into(),
        client_id: "client".into(),
        command: BrowserControlCommand::Status,
        operation_id: None,
        expected_revision: None,
        lease_token: None,
        input: None,
    };
    assert_eq!(
        files::list_files(&fixture, &list(&boot, 7)).await.err(),
        expected
    );
    fixture.calls(&["known", "status"]);
    assert_eq!(
        files::read_file(&fixture, &read(&boot, 7)).await.err(),
        expected
    );
    fixture.calls(&["known", "bound", "read-status"]);
    for result in [
        files::write_file(&fixture, &write).await.err(),
        files::delete_file(&fixture, &delete).await.err(),
        files::rename_file(&fixture, &rename).await.err(),
    ] {
        assert_eq!(result, expected);
    }
    fixture.calls(&["known", "status", "known", "status", "known", "status"]);
    assert_eq!(
        files::browser(&fixture, &browser(&boot, 7)).await.err(),
        expected_browser
    );
    fixture.calls(&["known", "status"]);
    assert_eq!(
        files::browser_control(&fixture, &control).await.err(),
        expected_browser
    );
    fixture.calls(&["known", "status"]);
}

#[tokio::test]
async fn bound_read_retains_original_home_and_fallback_checks_content() {
    let boot = "a".repeat(32);
    for home in [
        None,
        Some(HomeVolumeMode::LegacySnapshot),
        Some(HomeVolumeMode::NativeVctEmptyV1),
    ] {
        let fixture = Fixture::new(home, &boot);
        assert!(matches!(
            files::read_file(&fixture, &read(&boot, 7)).await,
            Err(AdapterError::Unsupported(_))
        ));
        fixture.calls(&["known"]);
    }
    let mut fixture = Fixture::new(Some(HomeVolumeMode::NativeVctFullHomeV2), &boot);
    assert_eq!(
        files::read_file(&fixture, &read(&boot, 7)).await.unwrap(),
        receipt()
    );
    fixture.calls(&["known", "bound", "read-status", "read-exchange", "content"]);
    fixture.bound = true;
    assert_eq!(
        files::read_file(&fixture, &read(&boot, 7)).await.unwrap(),
        receipt()
    );
    fixture.calls(&["known", "bound"]);
}
