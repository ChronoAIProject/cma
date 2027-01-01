use super::*;
use layer2_core::sandbox_usage::UsageEventKind;
pub(super) use std::sync::atomic::Ordering;
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64},
    },
    time::UNIX_EPOCH,
};

pub(super) fn at(n: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(n)
}
pub(super) fn transient() -> FundingError {
    FundingError::Retryable("lost response".into())
}

#[derive(Default)]
pub(super) struct MemoryState {
    pub(super) values: Mutex<HashMap<String, SandboxBillingState>>,
    pub(super) events: Mutex<Vec<UsageEvent>>,
    pub(super) sandbox: Mutex<Option<Sandbox>>,
    pub(super) writes: Mutex<Vec<SandboxBillingState>>,
    pub(super) fail_save: AtomicBool,
    pub(super) load_barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
    pub(super) fail_adoption: AtomicBool,
    pub(super) lose_adoption_ack: AtomicBool,
}
#[async_trait]
impl FundingStateStore for MemoryState {
    async fn load(&self, id: &SandboxId) -> Result<Option<SandboxBillingState>, FundingError> {
        let state = self.values.lock().unwrap().get(id.as_str()).cloned();
        let barrier = self.load_barrier.lock().unwrap().take();
        if let Some(barrier) = barrier {
            barrier.wait().await;
            barrier.wait().await;
        }
        Ok(state)
    }
    async fn save(&self, state: &mut SandboxBillingState) -> Result<(), FundingError> {
        if self.fail_save.swap(false, Ordering::SeqCst) {
            return Err(transient());
        }
        let mut values = self.values.lock().unwrap();
        let adoption = state.pending.is_none()
            && values
                .get(&state.sandbox_id)
                .is_some_and(|saved| saved.pending.is_some());
        if adoption && self.fail_adoption.swap(false, Ordering::SeqCst) {
            return Err(transient());
        }
        if values.get(&state.sandbox_id).map_or(0, |v| v.revision) != state.revision {
            return Err(FundingError::Conflict);
        }
        state.revision += 1;
        values.insert(state.sandbox_id.clone(), state.clone());
        self.writes.lock().unwrap().push(state.clone());
        if adoption && self.lose_adoption_ack.swap(false, Ordering::SeqCst) {
            return Err(transient());
        }
        Ok(())
    }
    async fn events(&self, _: &SandboxId, after: u64) -> Result<Vec<UsageEvent>, FundingError> {
        Ok(self
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.revision > after)
            .cloned()
            .collect())
    }
    async fn checkpoint(&self, _: &SandboxId, _: SystemTime) -> Result<(), FundingError> {
        Ok(())
    }
    async fn due(&self, now: u64) -> Result<Vec<SandboxBillingState>, FundingError> {
        Ok(self
            .values
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.unbilled_generation.is_none() && s.retry_at <= now)
            .cloned()
            .collect())
    }
    async fn sandbox(&self, _: &SandboxId) -> Result<Option<Sandbox>, FundingError> {
        Ok(self.sandbox.lock().unwrap().clone())
    }
}
#[derive(Default)]
pub(super) struct Control {
    pub(super) deadlines: Mutex<Vec<u64>>,
    pub(super) pauses: Mutex<Vec<String>>,
    pub(super) fail_deadline: AtomicBool,
}
#[async_trait]
impl FundingControl for Control {
    async fn deadline(&self, runtime: FundedRuntime<'_>) -> Result<(), FundingError> {
        if self.fail_deadline.load(Ordering::SeqCst) {
            return Err(transient());
        }
        self.deadlines.lock().unwrap().push(runtime.until());
        Ok(())
    }
    async fn pause(
        &self,
        _: FundingRuntime<'_>,
        detail: &str,
        _: SystemTime,
    ) -> Result<(), FundingError> {
        self.pauses.lock().unwrap().push(detail.into());
        Ok(())
    }
}
pub(super) struct Provider {
    pub(super) store: Arc<MemoryState>,
    pub(super) now: AtomicU64,
    pub(super) quotes: AtomicU64,
    pub(super) requests: Mutex<Vec<ReserveRequest>>,
    pub(super) receipts: Mutex<HashMap<String, FundingWindow>>,
    pub(super) recoveries: Mutex<Vec<String>>,
    pub(super) evidence: Mutex<Vec<EvidenceRequest>>,
    pub(super) quoted: Mutex<Option<FundingQuote>>,
    pub(super) fail_quote: Mutex<Option<FundingError>>,
    pub(super) fail_reserve: Mutex<Option<FundingError>>,
    pub(super) lose_reserve: AtomicBool,
    pub(super) lose_evidence: AtomicBool,
    pub(super) fail_evidence: Mutex<Option<FundingError>>,
    pub(super) fail_recover: AtomicBool,
}
impl Provider {
    pub(super) fn new(store: Arc<MemoryState>) -> Arc<Self> {
        Arc::new(Self {
            store,
            now: AtomicU64::new(100),
            quotes: AtomicU64::new(0),
            requests: Mutex::new(vec![]),
            receipts: Mutex::new(HashMap::new()),
            recoveries: Mutex::new(Vec::new()),
            evidence: Mutex::new(vec![]),
            quoted: Mutex::new(None),
            fail_quote: Mutex::new(None),
            fail_reserve: Mutex::new(None),
            lose_reserve: AtomicBool::new(false),
            lose_evidence: AtomicBool::new(false),
            fail_evidence: Mutex::new(None),
            fail_recover: AtomicBool::new(false),
        })
    }
}
#[async_trait]
impl FundingProvider for Provider {
    async fn quote(&self, request: QuoteRequest) -> Result<FundingQuote, FundingError> {
        assert!(
            self.store
                .values
                .lock()
                .unwrap()
                .contains_key(&request.sandbox_id),
            "owner operation must be durable before quote"
        );
        self.quotes.fetch_add(1, Ordering::SeqCst);
        if let Some(error) = self.fail_quote.lock().unwrap().clone() {
            return Err(error);
        }
        if let Some(quote) = self.quoted.lock().unwrap().clone() {
            return Ok(quote);
        }
        Ok(FundingQuote {
            quote_id: uuid::Uuid::new_v4().to_string(),
            owner_id: request.owner_id,
            sandbox_id: request.sandbox_id,
            maximum_allocation: request.allocation,
            accept_before: self.now.load(Ordering::SeqCst) + 900,
            receipt: serde_json::json!({"rate_card_version":1,"credits_per_unit":{"cpu":"0.000000010000"}}),
        })
    }
    async fn reserve(&self, request: ReserveRequest) -> Result<FundingWindow, FundingError> {
        assert_eq!(
            self.store.values.lock().unwrap()[&request.sandbox_id]
                .pending
                .as_ref(),
            Some(&request),
            "exact request must precede provider call"
        );
        self.requests.lock().unwrap().push(request.clone());
        if let Some(error) = self.fail_reserve.lock().unwrap().clone() {
            return Err(error);
        }
        let mut receipts = self.receipts.lock().unwrap();
        let previous = request
            .previous_window_id
            .as_ref()
            .and_then(|id| receipts.values().find(|w| &w.window_id == id));
        let from = previous.map_or(self.now.load(Ordering::SeqCst), |w| {
            w.covered_until.max(self.now.load(Ordering::SeqCst))
        });
        let receipt = receipts
            .entry(request.request_id.clone())
            .or_insert_with(|| FundingWindow {
                request_id: request.request_id.clone(),
                quote_id: request.quote_id.clone(),
                window_id: uuid::Uuid::new_v4().to_string(),
                owner_id: request.owner_id.clone(),
                sandbox_id: request.sandbox_id.clone(),
                runtime_generation: request.runtime_generation,
                allocation: request.allocation.clone(),
                covered_from: from,
                covered_until: from + request.seconds,
                receipt: serde_json::json!({"components":[]}),
            })
            .clone();
        if self.lose_reserve.swap(false, Ordering::SeqCst) {
            return Err(transient());
        }
        Ok(receipt)
    }
    async fn recover(&self, id: &str) -> Result<Option<FundingWindow>, FundingError> {
        self.recoveries.lock().unwrap().push(id.into());
        if self.fail_recover.load(Ordering::SeqCst) {
            return Err(transient());
        }
        Ok(self.receipts.lock().unwrap().get(id).cloned())
    }
    async fn settle(&self, request: EvidenceRequest) -> Result<(), FundingError> {
        let state = &self.store.values.lock().unwrap()[&request.sandbox_id];
        assert_eq!(
            state.windows[0].evidence.as_ref(),
            Some(&request),
            "freeze before first send"
        );
        self.evidence.lock().unwrap().push(request);
        if let Some(error) = self.fail_evidence.lock().unwrap().take() {
            return Err(error);
        }
        if self.lose_evidence.swap(false, Ordering::SeqCst) {
            return Err(transient());
        }
        Ok(())
    }
}
pub(super) struct Harness {
    pub(super) state: Arc<MemoryState>,
    pub(super) provider: Arc<Provider>,
    pub(super) control: Arc<Control>,
    pub(super) adapter: Arc<ProviderFundingAdapter>,
    pub(super) sandbox: Sandbox,
}
impl Harness {
    pub(super) fn new() -> Self {
        let state = Arc::new(MemoryState::default());
        let provider = Provider::new(state.clone());
        let control = Arc::new(Control::default());
        let adapter = ProviderFundingAdapter::new(provider.clone(), state.clone(), control.clone());
        let sandbox = sandbox();
        *state.sandbox.lock().unwrap() = Some(sandbox.clone());
        Self {
            state,
            provider,
            control,
            adapter,
            sandbox,
        }
    }
    pub(super) async fn saved(&self) -> SandboxBillingState {
        self.state.load(&self.sandbox.id).await.unwrap().unwrap()
    }
    pub(super) async fn fund(&self, now: u64) -> Result<Option<u64>, FundingError> {
        self.adapter.ensure_coverage(&self.sandbox, at(now)).await
    }
}

pub(super) fn event(sandbox: &Sandbox, revision: u64, from: u64, until: u64) -> UsageEvent {
    let allocation = maximum_allocation(sandbox);
    UsageEvent {
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        revision,
        source_seq: revision,
        kind: UsageEventKind::Checkpoint,
        started_at: from,
        ended_at: until,
        quantity: allocation.usage(until - from).unwrap(),
        next_allocation: allocation.clone(),
        allocation,
        status: "active".into(),
    }
}

pub(super) async fn pending() -> Harness {
    let h = Harness::new();
    h.provider.lose_reserve.store(true, Ordering::SeqCst);
    assert!(h.fund(100).await.is_err());
    *h.state.sandbox.lock().unwrap() = None;
    h.control.pauses.lock().unwrap().clear();
    h.control.deadlines.lock().unwrap().clear();
    h
}

pub(super) fn no_controls(h: &Harness) {
    assert!(h.control.pauses.lock().unwrap().is_empty());
    assert!(h.control.deadlines.lock().unwrap().is_empty());
}

pub(super) fn replacement(sandbox: &Sandbox) -> Sandbox {
    let mut next = sandbox.clone();
    next.lifecycle.runtime_generation_high_water = 2;
    let binding = next.runtime.as_mut().unwrap();
    binding.provision_generation = Some(2);
    binding.runtime_id = "runtime-replacement".into();
    next.revision += 1;
    next
}

pub(crate) fn excluded_funding() -> Arc<dyn SandboxFundingAdapter> {
    let h = Harness::new();
    *h.provider.fail_quote.lock().unwrap() = Some(FundingError::NotEnrolled);
    h.adapter
}
