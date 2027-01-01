//! Bounded correlation storage, preserving both the original call and returned reply owners.
use super::acp_identity_policy::pending_registration_allowed;
use std::{collections::HashMap, future::Future, pin::Pin, task::{Context, Poll}};

pub const MAX_PENDING_CALLS: usize = 128;

/// Concrete ingress admission and the original caller's pending-entry representation.
pub trait PendingStorage {
    type Policy: Clone;
    type Table;
    type Scope: Clone + Unpin;
    type Frame;
    type Entry;
    type Error;

    fn reserve_table(policy: &Self::Policy) -> Result<Self::Table, Self::Error>;
    fn reserve_call(policy: &Self::Policy, id: &str) -> Result<Self::Scope, Self::Error>;
    fn at_capacity() -> Self::Error;
    fn entry(answer: tokio::sync::oneshot::Sender<Self::Frame>, prompt: bool, storage: Option<Self::Scope>) -> Self::Entry;
}

pub struct PendingCalls<A: PendingStorage> {
    calls: HashMap<String, A::Entry>,
    policy: Option<A::Policy>,
    _storage: Option<A::Table>,
}

pub struct PendingReply<A: PendingStorage> {
    receiver: tokio::sync::oneshot::Receiver<A::Frame>,
    _storage: Option<A::Scope>,
}

impl<A: PendingStorage> Future for PendingReply<A> {
    type Output = Result<A::Frame, tokio::sync::oneshot::error::RecvError>;

    // formal: no decision — Poll the original oneshot receiver while retaining its scope.
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.receiver).poll(cx)
    }
}

impl<A: PendingStorage> PendingCalls<A> {
    // formal: blocked — Admit the original bounded table before allocating its capacity. | HashMap and typed ingress receipt | Preserve the original preallocation for admitted calls and unbounded legacy map. | hosted::acp::ingress::startup_tests::bounded_pending_calls_refuse_without_evicting_original_waiters
    pub fn new(policy: Option<&A::Policy>) -> Result<Self, A::Error> {
        let storage = policy.map(A::reserve_table).transpose()?;
        Ok(Self {
            calls: match policy {
                Some(_) => HashMap::with_capacity(MAX_PENDING_CALLS),
                None => HashMap::new(),
            },
            policy: policy.cloned(),
            _storage: storage,
        })
    }

    // formal: blocked — Refuse a full table or duplicate admitted correlation before channel allocation. | HashMap, Tokio oneshot and typed ingress | Observe the original optional policy and exact existing key, then preserve both channel owners. | hosted::acp::ingress::startup_tests::bounded_pending_calls_refuse_without_evicting_original_waiters
    pub fn register(&mut self, id: &str, prompt: bool) -> Result<PendingReply<A>, A::Error> {
        let admitted = self.policy.is_some();
        let entries = self.calls.len();
        let duplicate = (admitted && entries != MAX_PENDING_CALLS).then(|| self.calls.contains_key(id));
        if !pending_registration_allowed(admitted, entries, duplicate) {
            return Err(A::at_capacity());
        }
        let storage = self.policy.as_ref().map(|policy| A::reserve_call(policy, id)).transpose()?;
        let (answer, receiver) = tokio::sync::oneshot::channel();
        self.calls.insert(id.to_owned(), A::entry(answer, prompt, storage.clone()));
        Ok(PendingReply { receiver, _storage: storage })
    }

    // formal: no decision — Borrow the exact original map entry.
    pub fn get(&self, id: &str) -> Option<&A::Entry> {
        self.calls.get(id)
    }

    // formal: blocked — Remove only the original named pending waiter and preserve its returned owner. | HashMap | Return the actual entry including its retained storage. | hosted::acp::ingress::startup_tests::rpc_channel_custody_survives_removal_and_returned_json_survives_caller
    pub fn remove(&mut self, id: &str) -> Option<A::Entry> {
        self.calls.remove(id)
    }

    // formal: no decision — Clear the original entries through their ordinary drop.
    pub fn clear(&mut self) {
        self.calls.clear();
    }

    // formal: no decision — Borrow all original pending entries.
    pub fn values(&self) -> impl Iterator<Item = &A::Entry> {
        self.calls.values()
    }

    // formal: no decision — Read whether the original pending table is empty.
    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }
}

// formal: no decision — Preserve the fixed original ACP capability advertisement.
pub fn initialization_params(protocol_version: u32) -> serde_json::Value {
    serde_json::json!({
        "protocolVersion": protocol_version,
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "elicitation": { "url": {} },
            // Negotiate native structured failures instead of assistant text
            // followed by end_turn; this is part of the existing wire contract.
            "_meta": {
                "jetbrains": { "air": { "version": 1, "capabilities": ["sessionFailure"] } }
            },
        },
    })
}
