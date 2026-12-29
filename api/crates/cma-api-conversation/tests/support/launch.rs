use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use layer2_core::{
    trigger_domain::{
        Launch, LaunchAdmission, LaunchAdmissionResult, LaunchAuthorityClass, LaunchCommit,
        LaunchEvent, LaunchEventKind, LaunchPage, LaunchPageRequest, LaunchPlacementStats,
        LaunchResolution, LaunchSeed, LaunchStore, LaunchStoreError, LaunchTrustManifest,
        PublicTriggerId, RequirementsSnapshot, ReviewRequirements, TriggerId,
        MAX_LAUNCH_EVENT_LIMIT,
    },
    LaunchId, SubjectId,
};

pub(crate) const OWNER: &str = "owner";
pub(crate) const OTHER: &str = "other";
pub(crate) const LAUNCH_ID: &str = "lch_one";
pub(crate) const NOW: &str = "2026-09-05T00:00:00Z";

#[derive(Default)]
struct StoreState {
    launch: Option<Launch>,
    events: Vec<LaunchEvent>,
    launch_reads: usize,
    event_reads: Vec<(u64, u16)>,
    fail_launch: bool,
    fail_events: bool,
}

#[derive(Clone)]
pub(crate) struct TestLaunchStore {
    state: Arc<Mutex<StoreState>>,
}

impl TestLaunchStore {
    pub(crate) fn new(kinds: impl IntoIterator<Item = LaunchEventKind>) -> Self {
        let store = Self {
            state: Arc::new(Mutex::new(StoreState {
                launch: Some(test_launch()),
                ..StoreState::default()
            })),
        };
        for kind in kinds {
            store.append(kind);
        }
        store
    }

    pub(crate) fn append(&self, kind: LaunchEventKind) -> LaunchEvent {
        let mut state = self.state.lock().unwrap();
        let launch = state.launch.as_mut().unwrap();
        launch.event_head += 1;
        let event = LaunchEvent {
            launch_id: launch.id.clone(),
            seq: launch.event_head,
            appended_at: NOW.into(),
            kind,
        };
        state.events.push(event.clone());
        event
    }

    #[allow(dead_code)] // Used by the composed route tests.
    pub(crate) fn events(&self) -> Vec<LaunchEvent> {
        self.state.lock().unwrap().events.clone()
    }

    #[allow(dead_code)] // Used by the standalone route tests.
    pub(crate) fn swap_rows(&self, left: usize, right: usize) {
        self.state.lock().unwrap().events.swap(left, right);
    }

    #[allow(dead_code)] // Used by the composed route tests.
    pub(crate) fn reads(&self) -> (usize, Vec<(u64, u16)>) {
        let state = self.state.lock().unwrap();
        (state.launch_reads, state.event_reads.clone())
    }

    #[allow(dead_code)] // Used by the composed route tests.
    pub(crate) fn hide(&self) {
        self.state.lock().unwrap().launch = None;
    }

    #[allow(dead_code)] // Used by the composed route tests.
    pub(crate) fn transfer(&self) {
        self.state.lock().unwrap().launch.as_mut().unwrap().owner = SubjectId::new(OTHER);
    }

    #[allow(dead_code)] // Used by the composed route tests.
    pub(crate) fn fail_launches(&self) {
        self.state.lock().unwrap().fail_launch = true;
    }

    #[allow(dead_code)] // Used by the composed route tests.
    pub(crate) fn fail_event_reads(&self) {
        self.state.lock().unwrap().fail_events = true;
    }
}

#[async_trait]
impl LaunchStore for TestLaunchStore {
    async fn admit_launch(
        &self,
        _: LaunchAdmission,
    ) -> Result<LaunchAdmissionResult, LaunchStoreError> {
        unreachable!("the companion does not admit Launches")
    }

    async fn launch_by_command(
        &self,
        _: &SubjectId,
        _: &PublicTriggerId,
        _: &str,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        unreachable!("the companion does not replay commands")
    }

    async fn launch(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        let mut state = self.state.lock().unwrap();
        state.launch_reads += 1;
        if state.fail_launch {
            return Err(LaunchStoreError::Unavailable("test".into()));
        }
        Ok(state
            .launch
            .as_ref()
            .filter(|launch| &launch.id == id && &launch.owner == owner)
            .cloned())
    }

    async fn list_launches(
        &self,
        _: &SubjectId,
        _: &LaunchPageRequest,
    ) -> Result<LaunchPage, LaunchStoreError> {
        unreachable!("the companion does not list Launches")
    }

    async fn placement_stats(
        &self,
        _: &TriggerId,
    ) -> Result<Vec<LaunchPlacementStats>, LaunchStoreError> {
        unreachable!("the companion does not read placement statistics")
    }

    async fn commit_launch(&self, _: LaunchCommit) -> Result<Launch, LaunchStoreError> {
        unreachable!("the companion does not commit Launches")
    }

    async fn launch_events(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
        let mut state = self.state.lock().unwrap();
        state.event_reads.push((after, limit));
        if state.fail_events {
            return Err(LaunchStoreError::Unavailable("test".into()));
        }
        let launch = state
            .launch
            .as_ref()
            .filter(|launch| &launch.id == id && &launch.owner == owner)
            .ok_or(LaunchStoreError::NotFound)?;
        if after > launch.event_head || limit == 0 || limit > MAX_LAUNCH_EVENT_LIMIT {
            return Err(LaunchStoreError::InvalidCursor);
        }
        Ok(state
            .events
            .iter()
            .filter(|event| event.seq > after)
            .take(usize::from(limit))
            .cloned()
            .collect())
    }

    async fn due_launches(&self, _: &str, _: u16) -> Result<Vec<LaunchId>, LaunchStoreError> {
        unreachable!("the companion does not claim Launch work")
    }

    async fn claim_launch(
        &self,
        _: &LaunchId,
        _: &str,
        _: String,
        _: String,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        unreachable!("the companion does not claim Launch work")
    }
}

fn test_launch() -> Launch {
    let mut launch = Launch::new(LaunchSeed {
        trigger_id: TriggerId("trg_one".into()),
        revision_digest: "a".repeat(64),
        public_id: PublicTriggerId("pub_one".into()),
        owner: SubjectId::new(OWNER),
        authority: LaunchAuthorityClass::SandboxCreator,
        placement_id: None,
        referrer_origin: None,
        requirements: RequirementsSnapshot {
            services: vec![],
            checked_at: NOW.into(),
        },
        review: ReviewRequirements {
            needs: vec![],
            can_start_now: true,
        },
        trust: LaunchTrustManifest::none(),
        resolution: LaunchResolution::pending(),
        has_first_message: false,
        command_key_hash: "b".repeat(64),
        command_fingerprint: "c".repeat(64),
        created_at: NOW.into(),
    })
    .unwrap();
    launch.id = LaunchId(LAUNCH_ID.into());
    launch
}
