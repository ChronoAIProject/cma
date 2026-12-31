//! Verified raw evidence is reusable; redaction and release authority are not.
use super::*;
use crate::sandbox::{
    agent_io::CommandOutputBinding,
    agent_observation::output::OutputFlight,
    agent_output_index::{AgentOutputChange, AgentToolOutputState},
    store::{
        indexed::{AgentOutputMetadata, AgentOutputReader},
        AgentResponseCapture, AgentResponseLogStore,
    },
};
use cma_conversation_domain::read_custody::{row_source, RowSource};
use cma_conversation_domain::response_source::{
    output_memo_use, remembers_covered_read, OutputMemoUse,
};
use cma_conversation_domain::source_cache::cacheable_page;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, serde::Serialize)]
struct Memo {
    binding: Option<CommandOutputBinding>,
    metadata: AgentOutputMetadata,
    changes: BTreeMap<String, Vec<AgentOutputChange>>,
    tools: BTreeMap<String, AgentToolOutputState>,
    points: BTreeMap<u64, AgentLogEntry>,
    covered_reads: BTreeSet<[u8; 32]>,
    #[serde(skip)]
    cacheable: bool,
}
impl Memo {
    fn bytes(&self) -> usize {
        serde_json::to_vec(self).map_or(usize::MAX, |bytes| bytes.len())
    }
    fn bound(&mut self) {
        if !cacheable_page(self.bytes(), 0) {
            self.changes.clear();
            self.tools.clear();
            self.points.clear();
            self.covered_reads.clear();
            self.cacheable = false;
        }
    }
}

pub(super) struct MemoReader<'a> {
    store: &'a dyn AgentResponseLogStore,
    agent: &'a Agent,
    turn: Option<u64>,
    reader: Option<Box<dyn AgentOutputReader + 'a>>,
    memo: Arc<std::sync::Mutex<Memo>>,
    metadata: AgentOutputMetadata,
    operation_key: Option<[u8; 32]>,
}

impl<'a> MemoReader<'a> {
    pub(super) async fn open(
        store: &'a dyn AgentResponseLogStore,
        agent: &'a Agent,
        turn: Option<u64>,
        flight: &OutputFlight<'_>,
        mode: super::response::indexed::OutputCapture,
        binding: Option<&CommandOutputBinding>,
    ) -> Result<Option<AgentResponseCapture<Self>>, AgentReadError> {
        let operation_key = mode.key();
        let mut source = None;
        let memo_key: &[u8] = if binding.is_some() {
            b"bound-indexed"
        } else {
            b"indexed"
        };
        // A bound read may reuse only a complete operation from a capture
        // certified for this binding. Never extend it with another snapshot.
        let kept = flight.get::<Memo>(memo_key).map(|memo| {
            let covered = operation_key.map(|key| memo.covered_reads.contains(&key));
            let same_binding = memo.binding.as_ref() == binding;
            let serves = output_memo_use(same_binding, binding.is_some(), covered);
            (memo, serves)
        });
        if let Some((memo, serves)) = kept.filter(|(_, serves)| *serves != OutputMemoUse::Miss) {
            if serves == OutputMemoUse::Compare {
                let captured = mode
                    .open(store, agent, turn, binding)
                    .await
                    .map_err(capture_open_error)?
                    .ok_or_else(|| corrupt("indexed source disappeared"))?;
                if captured.advanced.is_some() {
                    return Ok(Some(captured.map(|reader| {
                        Self::new(store, agent, turn, reader, operation_key, binding.cloned())
                    })));
                }
                if serde_json::to_vec(captured.source.metadata()).ok()
                    != serde_json::to_vec(&memo.metadata).ok()
                {
                    return Err(capture_open_error(SandboxStoreError::SequenceConflict));
                }
                source = Some(captured.source);
            }
            let mut current = (*memo).clone();
            current.cacheable = true;
            return Ok(Some(AgentResponseCapture::exact(Self {
                store,
                agent,
                turn,
                reader: source,
                metadata: memo.metadata.clone(),
                memo: Arc::new(std::sync::Mutex::new(current)),
                operation_key,
            })));
        }
        Ok(mode
            .open(store, agent, turn, binding)
            .await
            .map_err(capture_open_error)?
            .map(|capture| {
                capture.map(|reader| {
                    Self::new(store, agent, turn, reader, operation_key, binding.cloned())
                })
            }))
    }

    fn new(
        store: &'a dyn AgentResponseLogStore,
        agent: &'a Agent,
        turn: Option<u64>,
        reader: Box<dyn AgentOutputReader + 'a>,
        operation_key: Option<[u8; 32]>,
        binding: Option<CommandOutputBinding>,
    ) -> Self {
        let metadata = reader.metadata().clone();
        Self {
            store,
            agent,
            turn,
            reader: Some(reader),
            metadata: metadata.clone(),
            memo: Arc::new(std::sync::Mutex::new(Memo {
                binding,
                metadata,
                changes: BTreeMap::new(),
                tools: BTreeMap::new(),
                points: BTreeMap::new(),
                covered_reads: BTreeSet::new(),
                cacheable: true,
            })),
            operation_key,
        }
    }
    pub(super) fn commit(&self) -> impl FnOnce(&OutputFlight<'_>) + use<> {
        let memo = self.memo.clone();
        let key = self.operation_key;
        move |flight| {
            let mut memo = memo.lock().unwrap().clone();
            if let Some(key) =
                key.filter(|_| remembers_covered_read(memo.cacheable, memo.covered_reads.len()))
            {
                memo.covered_reads.insert(key);
            }
            if cacheable_page(memo.bytes(), 0) {
                let memo_key: &[u8] = if memo.binding.is_some() {
                    b"bound-indexed"
                } else {
                    b"indexed"
                };
                flight.insert(memo_key, memo);
            }
        }
    }
    async fn open_source(&mut self) -> Result<(), SandboxStoreError> {
        let reader = self
            .store
            .agent_output_reader(self.agent, self.turn)
            .await?
            .ok_or_else(|| SandboxStoreError::Corrupt("indexed source disappeared".into()))?;
        if serde_json::to_vec(reader.metadata()).ok() != serde_json::to_vec(&self.metadata).ok() {
            return Err(SandboxStoreError::SequenceConflict);
        }
        self.reader = Some(reader);
        Ok(())
    }
    async fn reader(&mut self) -> Result<&mut Box<dyn AgentOutputReader + 'a>, SandboxStoreError> {
        match row_source(self.reader.is_some(), self.operation_key.is_some()) {
            RowSource::Held => {}
            RowSource::Reopen => self.open_source().await?,
            RowSource::Refuse => {
                return Err(SandboxStoreError::Corrupt(
                    "indexed cache did not cover its verified read".into(),
                ));
            }
        }
        Ok(self.reader.as_mut().unwrap())
    }
}
#[async_trait::async_trait]
impl AgentOutputReader for MemoReader<'_> {
    fn metadata(&self) -> &AgentOutputMetadata {
        &self.metadata
    }
    async fn changes(
        &mut self,
        from: u64,
        limit: u16,
    ) -> Result<Vec<AgentOutputChange>, SandboxStoreError> {
        if let Some(value) = self
            .memo
            .lock()
            .unwrap()
            .changes
            .get(&format!("{from}:{limit}"))
        {
            return Ok(value.clone());
        }
        let value = self.reader().await?.changes(from, limit).await?;
        self.memo
            .lock()
            .unwrap()
            .changes
            .insert(format!("{from}:{limit}"), value.clone());
        self.memo.lock().unwrap().bound();
        Ok(value)
    }
    async fn tool(&mut self, call: &str) -> Result<AgentToolOutputState, SandboxStoreError> {
        if let Some(value) = self.memo.lock().unwrap().tools.get(call) {
            return Ok(value.clone());
        }
        let value = self.reader().await?.tool(call).await?;
        self.memo
            .lock()
            .unwrap()
            .tools
            .insert(call.to_owned(), value.clone());
        self.memo.lock().unwrap().bound();
        Ok(value)
    }
    async fn points(&mut self, sequences: &[u64]) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        let cached: Option<Vec<_>> = {
            let memo = self.memo.lock().unwrap();
            sequences
                .iter()
                .map(|seq| memo.points.get(seq).cloned())
                .collect()
        };
        if let Some(rows) = cached {
            return Ok(rows);
        }
        let rows = self.reader().await?.points(sequences).await?;
        self.memo
            .lock()
            .unwrap()
            .points
            .extend(rows.iter().map(|row| (row.seq, row.clone())));
        self.memo.lock().unwrap().bound();
        Ok(rows)
    }
    async fn source_page(
        &mut self,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.memo.lock().unwrap().cacheable = false;
        self.reader().await?.source_page(after, limit).await
    }
    async fn open_message(&mut self) -> Result<String, SandboxStoreError> {
        self.memo.lock().unwrap().cacheable = false;
        self.reader().await?.open_message().await
    }
}
