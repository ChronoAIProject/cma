//! State owned by the native thread transport fixture.
use super::*;

pub struct Memory {
    pub calls: Vec<(String, String, Value)>,
    pub channels: BTreeMap<String, Value>,
    pub active: Value,
    pub archived: Value,
    pub message: Value,
    pub delay: Option<(String, String, Duration)>,
    pub status: StatusCode,
    pub create_accepted: bool,
    pub patch_response: Option<Value>,
    pub hook: Option<Box<dyn FnOnce() + Send>>,
    pub hook_path: String,
    pub hook_method: String,
    pub gate: Option<(String, String, super::super::sender_stop_tests::Gate)>,
}
pub struct App {
    pub backend: Arc<fake_cma::FakeCma>,
    pub(super) platform_base: String,
    pub memory: Arc<Mutex<Memory>>,
    pub state: ToolsState,
    pub sender_stop: Arc<crate::tools::SenderStopCoordinator>,
    pub definition: ChannelDefinition,
    pub event: EventRefPayload,
    pub activity: Activity,
    pub key: String,
    pub base: String,
    pub source_body: Value,
    pub(super) servers: Vec<JoinHandle<()>>,
}
impl Drop for App {
    fn drop(&mut self) {
        for server in &self.servers {
            server.abort();
        }
    }
}

impl App {
    pub fn change_on_read(&self, path: &str, change: impl FnOnce(&mut ChannelDefinition)) {
        let mut definition = self.definition.clone();
        change(&mut definition);
        let backend = self.backend.clone();
        let keys = self.state.keys.clone();
        let mut memory = self.memory.lock().unwrap();
        memory.hook_path = path.into();
        memory.hook = Some(Box::new(move || {
            backend.seed(
                definition.record_id.as_str(),
                &definition.owner.subject,
                seal_blob(
                    &keys,
                    &serde_json::to_vec(&definition.to_blob_json()).unwrap(),
                )
                .unwrap(),
            );
        }));
    }
}
