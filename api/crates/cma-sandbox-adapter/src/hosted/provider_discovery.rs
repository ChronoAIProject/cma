//! Reserve and select receipts from the original Hosted attachment records.
use super::attachment_discovery_policy::{
    attachment_forget_issue, attachment_forget_slot, attachment_identity_allowed,
    attachment_mutation_targets, attachment_pending_candidate_allowed,
    attachment_receipt_candidate, attachment_runtime_epoch_matches, attachment_stream_pin_allowed,
    attachment_supplied_fence, AttachmentIdentityRef, AttachmentTargets, ReceiptCandidate,
};
use super::hosted_control_transport::{HostedAttachmentIdentity, HostedMutation};
use super::provider_attachment_order::{
    AttachmentDomain, AttachmentOperation, AttachmentOrder, AttachmentReceipt,
};
use super::provider_attachment_scan::{attachment_orders_allow_issue, first_attachment_receipt};
use cma_runtime_wire::{runtime::RuntimeHandle, wire::v4::MutationProvenance, AgentSlot};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

pub struct AttachmentMutation {
    epoch: Option<u64>,
    operation: AttachmentOperation,
    issued: BTreeMap<AgentSlot, (u64, u64)>,
    _active: Vec<Arc<()>>,
}

impl AttachmentMutation {
    // formal: no decision — Return the original reservation epoch.
    pub fn epoch(&self) -> Option<u64> {
        self.epoch
    }

    // formal: no decision — Borrow the original operation key.
    pub fn operation(&self) -> &AttachmentOperation {
        &self.operation
    }

    // formal: blocked — Read the issued order for the requested slot. | Rust BTreeMap lookup | Return the exact slot's original reservation, if present. | attachment_discovery::actual_unadmitted_reservation_keeps_retry_and_epoch
    pub fn issued_order(&self, slot: &AgentSlot) -> Option<(u64, u64)> {
        self.issued.get(slot).copied()
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum DiscoveryRefusal {
    HistoryOrder,
    Identity,
    Superseded,
    Stream,
}

impl DiscoveryRefusal {
    // formal: no decision — Return the original public text for the typed refusal.
    pub fn diagnostic(&self) -> &'static str {
        match self {
            Self::HistoryOrder => {
                "attachment mutation history cannot order this operation at its originating fence"
            }
            Self::Identity => "attachment differs from the accepted runtime receipt",
            Self::Superseded => "attachment receipt was superseded or purged",
            Self::Stream => "attachment changed the pinned output stream",
        }
    }
}

pub type SelectedAttachment = (
    Option<HostedAttachmentIdentity>,
    Option<Arc<OnceLock<uuid::Uuid>>>,
);

pub struct AttachmentMutationPlan<'a> {
    domain: AttachmentDomain,
    slots: Vec<&'a AgentSlot>,
}

// formal: blocked — Select every original mutation slot before locking history. | Wire HostedMutation projection | Use attachment_mutation_targets and preserve the complete batch slot sequence. | attachment_discovery::actual_unadmitted_reservation_keeps_retry_and_epoch
pub fn attachment_mutation_plan(mutation: &HostedMutation) -> AttachmentMutationPlan<'_> {
    match attachment_mutation_targets(mutation.route()) {
        AttachmentTargets::None => AttachmentMutationPlan {
            domain: AttachmentDomain::Agent,
            slots: Vec::new(),
        },
        AttachmentTargets::Single => AttachmentMutationPlan {
            domain: AttachmentDomain::Agent,
            slots: mutation.slot().into_iter().collect(),
        },
        AttachmentTargets::Batch => {
            let HostedMutation::RestoreAndReopen(batch) = mutation else {
                unreachable!("batch route belongs to restore")
            };
            AttachmentMutationPlan {
                domain: AttachmentDomain::Sandbox,
                slots: batch
                    .request
                    .agents
                    .iter()
                    .map(|agent| &agent.agent_id)
                    .collect(),
            }
        }
    }
}

// formal: blocked — Reserve the actual ordered list of mutation slots. | Wire projection and Rust BTreeMap | Pass all slot decisions to attachment_orders_allow_issue before touching the sequence or history. | attachment_discovery::actual_unadmitted_reservation_keeps_retry_and_epoch
pub fn reserve_attachment(
    orders: &mut BTreeMap<(RuntimeHandle, AgentSlot), AttachmentOrder>,
    next_attachment_mutation: &mut u64,
    handle: &RuntimeHandle,
    plan: AttachmentMutationPlan<'_>,
    provenance: &MutationProvenance,
    operation: &str,
    epoch: Option<u64>,
) -> Result<AttachmentMutation, DiscoveryRefusal> {
    let mut issued = BTreeMap::new();
    let mut active = Vec::new();
    let origin = provenance.originating_fence;
    let operation_key = AttachmentOperation {
        domain: plan.domain,
        origin,
        boot: provenance.runtime.boot_id.clone(),
        operation: operation.to_owned(),
    };
    let observations: Vec<_> = plan
        .slots
        .iter()
        .map(|slot| {
            orders
                .get(&(handle.clone(), (*slot).clone()))
                .map(|order| order.can_issue(&operation_key))
        })
        .collect();
    if !attachment_orders_allow_issue(&observations) {
        return Err(DiscoveryRefusal::HistoryOrder);
    }
    for slot in plan.slots {
        *next_attachment_mutation += 1;
        let next = *next_attachment_mutation;
        let order = orders.entry((handle.clone(), slot.clone())).or_default();
        if let Some((sequence, reservation)) = order.issue(operation_key.clone(), next) {
            issued.insert(slot.clone(), (origin, sequence));
            active.push(reservation);
        }
    }
    Ok(AttachmentMutation {
        epoch,
        operation: operation_key,
        issued,
        _active: active,
    })
}

// formal: blocked — Forget only unadmitted operations within the original epoch. | Rust BTreeMap traversal | Apply attachment_runtime_epoch_matches, attachment_forget_issue and attachment_forget_slot before each original removal. | attachment_discovery::actual_unadmitted_reservation_keeps_retry_and_epoch
pub fn forget_unadmitted_attachment(
    orders: &mut BTreeMap<(RuntimeHandle, AgentSlot), AttachmentOrder>,
    handle: &RuntimeHandle,
    stamp: &AttachmentMutation,
    epoch: Option<u64>,
) {
    if !attachment_runtime_epoch_matches(epoch, stamp.epoch) {
        return;
    }
    for (slot, order) in &stamp.issued {
        if let std::collections::btree_map::Entry::Occupied(mut slot) =
            orders.entry((handle.clone(), slot.clone()))
        {
            let entry = slot.get_mut();
            // A concurrent retry may have received a reply or caused the effect.
            if attachment_forget_issue(
                entry.accepted,
                *order,
                entry
                    .issued
                    .get(&stamp.operation)
                    .map(|issued| (issued.retried, issued.sequence)),
            ) {
                entry.issued.remove(&stamp.operation);
            }
            if attachment_forget_slot(
                entry.issued.len(),
                entry.accepted,
                entry.has_forgotten_operations(),
            ) {
                slot.remove();
            }
        }
    }
}

// formal: blocked — Select the exact locally observed receipt and original stream. | Rust BTreeMap observations and Arc pointer retention | Select the first exact receipt, qualify the supplied fence and reject superseded identity. | attachment_discovery::actual_discovery_rejects_conflicting_receipts_before_reuse
pub fn select_attachment(
    supplied: Option<HostedAttachmentIdentity>,
    order: Option<&AttachmentOrder>,
    cached: Option<&AttachmentReceipt>,
    authority_fence: u64,
    conversation_id: &str,
) -> Result<SelectedAttachment, DiscoveryRefusal> {
    // A caller carrying its durable identity selects that exact candidate.
    // Legacy unqualified reconnect can try a successor in the selected domain.
    let selected = match supplied {
        Some(mut supplied) => {
            let candidates = [
                cached,
                order.and_then(|order| order.pending(AttachmentDomain::Sandbox)),
                order.and_then(|order| order.pending(AttachmentDomain::Agent)),
            ];
            let identities = candidates.map(|candidate| {
                candidate.map(|entry| {
                    (
                        entry.identity.boot_id.as_str(),
                        entry.identity.rt_op_id.as_str(),
                    )
                })
            });
            let local =
                first_attachment_receipt(&identities, &supplied.boot_id, &supplied.rt_op_id)
                    .and_then(|index| candidates[index]);
            if let Some(entry) = local {
                supplied.authority_fence = attachment_supplied_fence(
                    supplied.conversation_id.0.as_ref(),
                    entry.identity.conversation_id.0.as_ref(),
                    supplied.authority_fence,
                    entry.identity.authority_fence,
                )
                .ok_or(DiscoveryRefusal::Identity)?;
            } else if order.is_some_and(|slot| slot.settled(&supplied)) {
                return Err(DiscoveryRefusal::Superseded);
            }
            (Some(supplied), local.map(|entry| Arc::clone(&entry.stream)))
        }
        None => {
            let candidate = order
                .and_then(|slot| slot.pending(slot.selected_domain?))
                .filter(|pending| {
                    attachment_pending_candidate_allowed(
                        pending.identity.conversation_id.0.as_ref(),
                        conversation_id,
                        pending.identity.authority_fence,
                        authority_fence,
                    )
                });
            match attachment_receipt_candidate(
                candidate,
                cached,
                order.and_then(|slot| slot.accepted),
            ) {
                ReceiptCandidate::Selected(entry) => (
                    Some(entry.identity.clone()),
                    Some(Arc::clone(&entry.stream)),
                ),
                ReceiptCandidate::Unseen => (None, None),
                ReceiptCandidate::Superseded => return Err(DiscoveryRefusal::Superseded),
            }
        }
    };
    Ok(selected)
}

// formal: blocked — Qualify the original selected receipt and its pinned stream. | OnceLock and Wire identity projection | Apply the exact pin and identity rules to the actual observed values. | attachment_discovery::actual_discovery_rejects_conflicting_receipts_before_reuse
pub fn validate_selected_attachment(
    (mut identity, pinned_stream): SelectedAttachment,
    key: &(RuntimeHandle, AgentSlot),
    authority_fence: u64,
    conversation_id: &str,
) -> Result<SelectedAttachment, DiscoveryRefusal> {
    if let Some(identity) = &mut identity {
        if let Some(stream) = pinned_stream
            .as_ref()
            .and_then(|stream| stream.get().copied())
        {
            if !attachment_stream_pin_allowed(
                identity.stream_id.map(|stream| stream.as_u128()),
                stream.as_u128(),
            ) {
                return Err(DiscoveryRefusal::Stream);
            }
            identity.stream_id = Some(stream);
        }
    }
    if let Some(identity) = &identity {
        if !attachment_identity_allowed(
            AttachmentIdentityRef {
                runtime: identity.runtime.as_str(),
                slot: identity.slot.as_str(),
                conversation: identity.conversation_id.0.as_ref(),
                authority_fence: identity.authority_fence,
                boot: &identity.boot_id,
                operation: &identity.rt_op_id,
                stream: identity.stream_id.map(|stream| stream.as_u128()),
            },
            (key.0.as_str(), key.1.as_str(), conversation_id),
            authority_fence,
        ) {
            return Err(DiscoveryRefusal::Identity);
        }
    }
    Ok((identity, pinned_stream))
}
