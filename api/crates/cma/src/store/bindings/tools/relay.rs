//! Relay enrollment is distinct from the original provider open receipt.
use super::*;
use crate::config::ProviderToolRelay;
use crate::store::agent_control_transaction::restart::plan::{
    PinnedRestartDispatch, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
};
use crate::store::agent_tool_open::{read_verified, OpenIdentity, OpenPublication};
use crate::store::{AuthEncryptionKey, MongoSandboxCredentialStore};
use layer2_core::sandbox::store::AgentRestartSource;
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{MutationProvenance, RestartAgentResponse};
use layer3_adapter::AgentProcessAction;

pub(super) struct Authority {
    pub config: ProviderToolRelay,
    pub origin: String,
    pub custody: Arc<MongoSandboxCredentialStore>,
    signing: ring::hmac::Key,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub scope: Scope,
    pub request: AgentOpenRequest,
    pub fence: u64,
    pub origin: String,
    pub conversation: Option<String>,
    pub boot_id: Option<String>,
    pub confirmed: bool,
    pub migration_sequence: Option<u64>,
}

impl MongoProviderToolSource {
    pub(crate) fn with_relay(
        store: Arc<MongoSandboxStore>,
        custody: Arc<MongoSandboxCredentialStore>,
        config: Option<ProviderToolRelay>,
        origin: &str,
        encryption: &AuthEncryptionKey,
    ) -> std::result::Result<Arc<Self>, String> {
        let Some(config) = config else {
            return Ok(Self::new(store));
        };
        let origin = url::Url::parse(origin)
            .map_err(|_| "invalid provider relay origin")?
            .to_string();
        let namespace =
            serde_json::to_string(&[store.bindings.tool_relays.namespace().db.as_str(), &origin])
                .map_err(|_| "invalid provider relay namespace")?;
        Ok(Arc::new(Self {
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
            store,
            relay: Some(Authority {
                config,
                origin,
                custody,
                signing: encryption.provider_tool_signing_key(&namespace),
            }),
        }))
    }

    pub(super) fn relay_authority(&self, scope: &Scope) -> layer3_adapter::Result<&Authority> {
        self.relay
            .as_ref()
            .filter(|authority| authority.config.applies(&scope.binding_id, &scope.endpoint))
            .ok_or_else(refused)
    }

    pub(super) fn relay_binding(
        &self,
        binding: HostedProviderToolBinding,
        scope: &Scope,
    ) -> layer3_adapter::Result<HostedProviderToolBinding> {
        let authority = self.relay_authority(scope)?;
        binding.with_transport(&authority.origin, authority.capability(&scope.id()?).into())
    }

    pub(super) async fn relay_record(
        &self,
        scope: &Scope,
        session: &mut ClientSession,
    ) -> transaction::Result<Option<Record>> {
        self.store
            .bindings
            .tool_relays
            .find_one(doc! {"_id": scope.id()?})
            .session(&mut *session)
            .await?
            .as_ref()
            .map(|document| self.read_relay(document))
            .transpose()
            .map_err(Into::into)
    }

    pub(super) fn read_relay(&self, document: &Document) -> layer3_adapter::Result<Record> {
        let record: Record = read_record(document).map_err(unavailable)?;
        let authority = self.relay_authority(&record.scope)?;
        if document.get_str("_id").ok() != Some(record.scope.id()?.as_str())
            || record.origin != authority.origin
            || record.fence == 0
            || !record.request.has_valid_sha256()
            || !record.scope.matches_open(&record.request)
            || record.request.options.slot.0 != record.scope.agent_id.as_str()
            || record.confirmed && (record.conversation.is_none() || record.boot_id.is_none())
            || record.conversation.as_ref().is_some_and(|id| {
                id.is_empty() || id.len() > 512 || id.chars().any(char::is_control)
            })
        {
            return Err(refused());
        }
        Ok(record)
    }

    pub(super) async fn save_relay(
        &self,
        record: &Record,
        session: &mut ClientSession,
    ) -> transaction::Result<()> {
        let id = record.scope.id()?;
        let document = doc! {"_id": &id,"document_schema_version":DOCUMENT_SCHEMA_VERSION,"agent_id":record.scope.agent_id.as_str(),"record":record_bson(record).map_err(unavailable)?};
        self.read_relay(&document)?;
        self.store
            .bindings
            .tool_relays
            .replace_one(doc! {"_id":id}, document)
            .upsert(true)
            .session(session)
            .await?;
        Ok(())
    }

    pub(super) async fn relay_for_open(
        &self,
        attachment: HostedProviderToolBinding,
        scope: &Scope,
        previously_opened: bool,
        session: &mut ClientSession,
    ) -> transaction::Result<HostedProviderToolBinding> {
        let (_, request, fence, _) = attachment.scope();
        let numbered = if scope.numbered_open.is_some() {
            Some(
                self.read_numbered_open(scope, request, fence, session)
                    .await?,
            )
        } else {
            None
        };
        let Some(authority) = self
            .relay
            .as_ref()
            .filter(|a| a.config.applies(&scope.binding_id, &scope.endpoint))
        else {
            return Ok(attachment);
        };
        let existing = self.relay_record(scope, session).await?;
        if existing
            .as_ref()
            .is_some_and(|record| record.request != *request || record.fence > fence)
        {
            return Err(refused().into());
        }
        let retain_relay = match numbered {
            Some((row, OpenPublication::Pending))
                if !existing.as_ref().is_some_and(|record| record.confirmed) =>
            {
                self.predecessor_used_relay(&row, scope, request, fence, session)
                    .await?
            }
            _ => false,
        };
        // Existing connections change transport only through idle maintenance.
        // A successor may enroll setup for the predecessor's confirmed relay.
        if existing.is_none() && previously_opened && !retain_relay {
            return Ok(attachment);
        }
        let mut record = existing.unwrap_or_else(|| Record {
            scope: scope.clone(),
            request: request.clone(),
            fence,
            origin: authority.origin.clone(),
            conversation: None,
            boot_id: None,
            confirmed: false,
            migration_sequence: None,
        });
        record.fence = fence;
        self.save_relay(&record, session).await?;
        if record.confirmed || !previously_opened || retain_relay {
            Ok(self.relay_binding(attachment, scope)?)
        } else {
            Ok(attachment)
        }
    }

    pub(super) async fn read_numbered_open(
        &self,
        scope: &Scope,
        request: &AgentOpenRequest,
        fence: u64,
        session: &mut ClientSession,
    ) -> transaction::Result<(Document, OpenPublication)> {
        let snapshot =
            crate::store::agent_provenance::read_snapshot(&self.store, &scope.agent_id, session)
                .await?;
        let row = self
            .store
            .agents
            .find_one(doc! {"_id": scope.agent_id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or_else(refused)?;
        let field = if row.contains_key(PINNED_RESTART_DISPATCH) {
            PINNED_RESTART_DISPATCH
        } else {
            SETTLED_RESTART_DISPATCH
        };
        let pinned: PinnedRestartDispatch = read_witness(&row, field)?;
        if pinned.attachment != *request {
            return Err(refused().into());
        }
        let identity = OpenIdentity {
            effect_id: &request.operation_id,
            request_sha256: &pinned.payload_sha256,
            provenance: &pinned.provenance,
            conversation_id: request.resume_conversation.as_deref(),
            write_fence: fence,
        };
        let status = read_verified(&self.store, session, &snapshot.resource.lineage, &identity)
            .await
            .map_err(unavailable)?
            .ok_or_else(refused)?;
        Ok((row, status))
    }

    // formal: blocked — Read the selected retained predecessor's Relay. | async MongoDB and BSON observations | The relay_writer, relay_attachment, relay_predecessor and relay_retained rules qualify the exact live writer and original attachment. | sandbox::agent_worker_tests::cleanup_scheduling_tests::durable_control_tests::boundaries::c5_stop_first_prompt_restart_without_conflict
    async fn predecessor_used_relay(
        &self,
        row: &Document,
        scope: &Scope,
        request: &AgentOpenRequest,
        fence: u64,
        session: &mut ClientSession,
    ) -> transaction::Result<bool> {
        use crate::store::agent_control_transaction::restart_dispatch::read_claimed_work;

        let agent = crate::store::agents::read_agent(row).map_err(unavailable)?;
        let work = read_claimed_work(row, &agent).map_err(unavailable)?;
        let source = work.acceptance.source.as_ref().ok_or_else(refused)?;
        let current: PinnedRestartDispatch = read_witness(row, PINNED_RESTART_DISPATCH)?;
        let current_time = mongodb::bson::DateTime::now().timestamp_millis();
        use cma_operation_runner::fenced_timeout::restart_receiver_rules::{
            relay_attachment, relay_predecessor, relay_retained, relay_writer, RelayPin,
            RelayPredecessor, RelayWriter,
        };
        let writer = RelayWriter {
            kind: work.lease.op_kind,
            phase: work.lease.phase,
            until_ms: work.lease.lease_until_ms,
            deadline_ms: work.lease.deadline_at_ms,
            operation: &work.lease.op_id,
            fence: work.lease.op_fence,
            origin: work.lease.originating_fence(),
        };
        let pin = RelayPin {
            operation: &current.operation_id,
            fence: current.write_fence,
            origin: current.provenance.originating_fence,
        };
        if !relay_writer(writer, pin, fence, current_time) {
            return Err(refused().into());
        }
        use cma_operation_runner::fenced_timeout::restart_store_rules::{
            restart_pin_runtime, RestartPinRuntime,
        };
        let runtime = source.runtime();
        let observed_runtime = &current.provenance.runtime;
        let runtime_matches = restart_pin_runtime(
            RestartPinRuntime {
                sandbox: &observed_runtime.sandbox_id,
                generation: observed_runtime.generation,
                home: &observed_runtime.home_identity,
                boot: &observed_runtime.boot_id,
            },
            RestartPinRuntime {
                sandbox: runtime.sandbox_id.as_str(),
                generation: runtime.generation,
                home: &runtime.home_identity,
                boot: &runtime.boot_id,
            },
        );
        if !relay_attachment(
            &current.attachment,
            request,
            AgentOpenRequest::eq,
            runtime_matches,
            current.provenance.workspace_id.as_deref(),
            source.stop.workspace_id.as_str(),
            scope.runtime.boot_id.as_deref(),
            scope.runtime.provision_generation,
            &runtime.boot_id,
            runtime.generation,
            request.resume_conversation.as_deref(),
            &source.conversation_id,
        ) {
            return Err(refused().into());
        }
        let (open, numbered) = match relay_predecessor(work.acceptance.next_incarnation) {
            RelayPredecessor::Refuse => return Err(refused().into()),
            RelayPredecessor::Original => {
                // The original hosted attachment has a stable identity even when
                // its v4 runtime mutation uses a separate effect key.
                let operation = AgentProcessAction::Open.operation_id(scope.agent_id.as_str(), 1);
                (
                    AgentOpenRequest::new(operation, request.options.clone(), None),
                    false,
                )
            }
            RelayPredecessor::Numbered(incarnation) => {
                (settled_predecessor(row, scope, source, incarnation)?, true)
            }
        };
        let mut predecessor = scope.clone();
        if source.qualified_runtime.is_some() {
            predecessor.runtime =
                crate::store::agent_stop_runtime::historical_relay_binding(row, source)
                    .map_err(unavailable)?;
        }
        predecessor.request_sha256.clone_from(&open.request_sha256);
        predecessor.numbered_open = numbered.then(|| open.operation_id.clone());
        let previous = self.relay_record(&predecessor, session).await?;
        Ok(relay_retained(
            previous.as_ref().map(|record| {
                (
                    record.confirmed,
                    &record.request,
                    record.conversation.as_deref(),
                    record.boot_id.as_deref(),
                )
            }),
            &open,
            AgentOpenRequest::eq,
            request.resume_conversation.as_deref(),
            predecessor.runtime.boot_id.as_deref(),
        ))
    }

    pub(super) async fn confirm_relay_open(
        &self,
        attachment: &HostedProviderToolBinding,
        scope: &Scope,
        conversation: &str,
        session: &mut ClientSession,
    ) -> transaction::Result<()> {
        if attachment.transport_origin().is_none() {
            return Ok(());
        }
        let mut record = self
            .relay_record(scope, session)
            .await?
            .ok_or_else(refused)?;
        let expected = self.relay_binding(attachment.clone(), scope)?;
        if !expected.same_transport(attachment)
            || record.fence != attachment.scope().2
            || record
                .conversation
                .as_deref()
                .is_some_and(|id| id != conversation)
            || record.migration_sequence.is_some() && !record.confirmed
        {
            return Err(refused().into());
        }
        record.conversation = Some(conversation.into());
        record.boot_id = Some(attachment.observed().ok_or_else(refused)?.boot_id.clone());
        record.confirmed = true;
        self.save_relay(&record, session).await
    }
}

fn read_witness<T: serde::de::DeserializeOwned>(
    row: &Document,
    field: &str,
) -> layer3_adapter::Result<T> {
    let value = row.get(field).cloned().ok_or_else(refused)?;
    mongodb::bson::deserialize_from_bson(value).map_err(unavailable)
}

fn matches_restart_runtime(
    provenance: &MutationProvenance,
    source: &AgentRestartSource,
    runtime: &layer2_core::sandbox::store::AgentRuntimeLineage,
) -> bool {
    provenance.workspace_id.as_deref() == Some(source.stop.workspace_id.as_str())
        && provenance.runtime.sandbox_id == runtime.sandbox_id.as_str()
        && provenance.runtime.generation == runtime.generation
        && provenance.runtime.boot_id == runtime.boot_id
        && provenance.runtime.home_identity == runtime.home_identity
}

fn settled_predecessor(
    row: &Document,
    scope: &Scope,
    source: &AgentRestartSource,
    incarnation: u64,
) -> layer3_adapter::Result<AgentOpenRequest> {
    let previous: PinnedRestartDispatch = read_witness(row, SETTLED_RESTART_DISPATCH)?;
    let finality = row
        .get_document("agent_restart_finality")
        .map_err(unavailable)?;
    let provenance: MutationProvenance = read_witness(finality, "provenance")?;
    let response: RestartAgentResponse = read_witness(finality, "response")?;
    let attachment = row
        .get_document("runtime_attachment")
        .map_err(unavailable)?;
    let effect = DeterministicKeyTree::new(
        scope.agent_id.as_str(),
        &previous.operation_id,
        previous.provenance.originating_fence,
    )
    .supervisor_operation_key("restart_agent");
    if finality.get_str("operation").ok() != Some("restart")
        || provenance != previous.provenance
        || !matches_restart_runtime(&provenance, source, &source.stop.runtime)
        || provenance.originating_fence == 0
        || provenance.originating_fence > previous.write_fence
        || previous.write_fence >= source.stop.originating_fence
        || response.authority_fence != previous.write_fence
        || previous.attachment.operation_id != effect.as_str()
        || response.receipt.rt_op_id != effect.as_str()
        || response.receipt.reopened.agent_id.as_str() != scope.agent_id.as_str()
        || response.receipt.reopened.conversation_id.0.as_ref() != source.conversation_id
        || attachment.get_str("rt_op_id").ok() != Some(effect.as_str())
        || attachment.get_str("runtime_id").ok() != Some(scope.runtime.runtime_id.as_str())
        || attachment.get_i64("authority_fence").ok()
            != Some(i64::try_from(previous.write_fence).map_err(unavailable)?)
        || attachment.get_str("boot_id").ok() != Some(source.stop.runtime.boot_id.as_str())
        || attachment.get_str("conversation_id").ok() != Some(source.conversation_id.as_str())
        || attachment.get_i64("conversation_generation").ok()
            != Some(i64::try_from(incarnation).map_err(unavailable)?)
        || previous.attachment.resume_conversation.as_deref()
            != Some(source.conversation_id.as_str())
        || !previous.attachment.has_valid_sha256()
    {
        return Err(refused());
    }
    Ok(previous.attachment)
}

impl Authority {
    pub(super) fn capability(&self, id: &str) -> String {
        let signature = ring::hmac::sign(&self.signing, id.as_bytes());
        let hex: String = signature
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("cma_pt_{id}_{hex}")
    }

    pub(super) fn verify<'a>(&self, value: &'a str) -> layer3_adapter::Result<&'a str> {
        let (id, signature) = value
            .strip_prefix("cma_pt_")
            .and_then(|value| value.split_once('_'))
            .ok_or_else(refused)?;
        if [id, signature].iter().any(|value| {
            value.len() != 64
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return Err(refused());
        }
        let bytes: Vec<u8> = (0..64)
            .step_by(2)
            .map(|offset| {
                u8::from_str_radix(&signature[offset..offset + 2], 16).map_err(|_| refused())
            })
            .collect::<layer3_adapter::Result<_>>()?;
        ring::hmac::verify(&self.signing, id.as_bytes(), &bytes).map_err(|_| refused())?;
        Ok(id)
    }
}
