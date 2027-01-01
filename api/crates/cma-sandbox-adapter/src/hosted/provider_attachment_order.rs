//! Receipt fences belong to the runtime mutation scope. The local first
//! issue sequence breaks ties within a scope. The receiver resolves competing scopes.
use super::hosted_control_transport::HostedAttachmentIdentity;
use std::{collections::BTreeMap, sync::Arc};

pub use crate::hosted_attachment_order_policy::AttachmentDomain;
use crate::hosted_attachment_order_policy::{
    attachment_confirmation_allowed, attachment_eviction_candidate, attachment_forgotten,
    attachment_invalidation_cleared, attachment_is_settled, attachment_issuance,
    attachment_new_issue, attachment_open_domain, attachment_order_advances,
    attachment_renewal, EvictionObservation, IssuanceRoute, NewIssue,
    SettledObservation,
};

pub struct AttachmentReceipt {
    pub identity: HostedAttachmentIdentity,
    pub stream: Arc<std::sync::OnceLock<uuid::Uuid>>,
}

#[derive(Clone, Copy)]
pub struct LinkAuthority {
    pub fence: u64,
    pub receipt_domain: Option<AttachmentDomain>,
}

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub struct AttachmentOperation {
    pub domain: AttachmentDomain,
    pub origin: u64,
    pub boot: String,
    pub operation: String,
}

#[derive(Default)]
struct DomainOrder {
    latest: (u64, u64),
    authority: u64,
    forgotten_through: u64,
    pending: Option<AttachmentReceipt>,
}

#[derive(Default)]
pub struct AttachmentOrder {
    domains: [DomainOrder; 2],
    // Retained through Purge so a delayed reply cannot republish that slot.
    pub accepted: Option<(u64, u64)>,
    pub selected_domain: Option<AttachmentDomain>,
    pub invalidated_link: Option<u64>,
    pub issued: BTreeMap<AttachmentOperation, IssuedAttachmentOrder>,
}

pub struct IssuedAttachmentOrder {
    pub sequence: u64,
    pub retried: bool,
    active: std::sync::Weak<()>,
    pub invalidates_link: bool,
}

impl AttachmentOrder {
    // formal: blocked — Decide admission from the actual scope and history before an eviction read. | Rust BTreeMap and Arc counts | Call attachment_issuance and evaluate the complete eviction predicate only for its requested route. | attachment_order::actual_history_refuses_live_eviction_and_confirms_only_the_original_stream
    pub fn can_issue(&self, key: &AttachmentOperation) -> bool {
        let scope = &self.domains[key.domain as usize];
        match attachment_issuance(
            key.origin,
            scope.latest.0,
            self.issued.contains_key(key),
            scope.forgotten_through,
            self.issued.len(),
        ) {
            IssuanceRoute::Allow => true,
            IssuanceRoute::Refuse => false,
            IssuanceRoute::ObserveEviction => self.eviction_candidate(key).is_some(),
        }
    }

    // formal: blocked — Choose the earliest eligible original retained history entry. | Rust BTreeMap traversal and Arc strong counts | Project every ordered history entry and call attachment_eviction_candidate over all observations. | attachment_order::actual_history_refuses_live_eviction_and_confirms_only_the_original_stream
    fn eviction_candidate(&self, next: &AttachmentOperation) -> Option<&AttachmentOperation> {
        let entries: Vec<_> = self.issued.iter().collect();
        let rows: Vec<_> = entries
            .iter()
            .map(|(key, issued)| EvictionObservation {
                domain: key.domain,
                origin: key.origin,
                sequence: issued.sequence,
                accepted: self.accepted,
                pending: self.pending(key.domain).is_some(),
                latest: self.latest(key.domain),
                active: issued.active.strong_count(),
                invalidates_link: issued.invalidates_link,
            })
            .collect();
        attachment_eviction_candidate(&rows, next.domain, next.origin).map(|index| entries[index].0)
    }

    // formal: blocked — Keep retries bound to their original sequence, else apply the exact insertion route. | Rust BTreeMap and Weak Arc | Preserve the original retry reservation and apply attachment_new_issue before modifying history. | attachment_order::actual_history_refuses_live_eviction_and_confirms_only_the_original_stream
    pub fn issue(&mut self, key: AttachmentOperation, sequence: u64) -> Option<(u64, Arc<()>)> {
        if let Some(issued) = self.issued.get_mut(&key) {
            issued.retried = true;
            let active = issued.active.upgrade().unwrap_or_else(|| Arc::new(()));
            issued.active = Arc::downgrade(&active);
            return Some((issued.sequence, active));
        }
        match attachment_new_issue(
            key.origin,
            self.domains[key.domain as usize].latest.0,
            self.issued.len(),
        ) {
            NewIssue::Stale => return None,
            NewIssue::EvictThenInsert => {
                let oldest = self
                    .eviction_candidate(&key)
                    .expect("admitted history has room")
                    .clone();
                let scope = &mut self.domains[oldest.domain as usize];
                scope.forgotten_through =
                    attachment_renewal(oldest.origin, scope.forgotten_through).1;
                self.issued.remove(&oldest);
            }
            NewIssue::Insert => {}
        }
        let active = Arc::new(());
        self.issued.insert(
            key,
            IssuedAttachmentOrder {
                sequence,
                retried: false,
                active: Arc::downgrade(&active),
                invalidates_link: false,
            },
        );
        Some((sequence, active))
    }

    // formal: core — Apply the checked rule to the original attachment observations. | hosted_attachment_order_policy::attachment_forgotten
    pub fn has_forgotten_operations(&self) -> bool {
        attachment_forgotten(
            self.domains[0].forgotten_through,
            self.domains[1].forgotten_through,
        )
    }

    // formal: core — Apply the checked rule to the original attachment observations. | hosted_attachment_order_policy::attachment_order_advances
    pub fn advance(
        &mut self,
        operation: &AttachmentOperation,
        order: (u64, u64),
        fence: u64,
    ) -> bool {
        let scope = &mut self.domains[operation.domain as usize];
        if !attachment_order_advances(order, scope.latest, fence, scope.authority) {
            return false;
        }
        scope.pending = None;
        scope.latest = order;
        scope.authority = fence;
        true
    }

    // formal: no decision — Store or borrow the original attachment field unchanged.
    pub fn select(&mut self, domain: AttachmentDomain) {
        let order = self.domains[domain as usize].latest;
        self.selected_domain = Some(domain);
        self.accepted = Some(order);
    }

    // formal: no decision — Store or borrow the original attachment field unchanged.
    pub fn pending(&self, domain: AttachmentDomain) -> Option<&AttachmentReceipt> {
        self.domains[domain as usize].pending.as_ref()
    }

    // formal: no decision — Store or borrow the original attachment field unchanged.
    pub fn remember_pending(&mut self, domain: AttachmentDomain, receipt: AttachmentReceipt) {
        self.domains[domain as usize].pending = Some(receipt);
    }

    // formal: no decision — Store or borrow the original attachment field unchanged.
    pub fn raise_pending_authority(&mut self, domain: AttachmentDomain, fence: u64) {
        self.domains[domain as usize]
            .pending
            .as_mut()
            .unwrap()
            .identity
            .authority_fence = fence;
    }

    // formal: no decision — Store or borrow the original attachment field unchanged.
    pub fn latest(&self, domain: AttachmentDomain) -> (u64, u64) {
        self.domains[domain as usize].latest
    }

    // formal: blocked — Check all original issued records for the exact settled receipt. | Rust BTreeMap traversal | Pass the full original ordered observations into attachment_is_settled. | attachment_order::actual_history_refuses_live_eviction_and_confirms_only_the_original_stream
    pub fn settled(&self, identity: &HostedAttachmentIdentity) -> bool {
        let rows: Vec<_> = self
            .issued
            .iter()
            .map(|(operation, issued)| SettledObservation {
                boot: &operation.boot,
                operation: &operation.operation,
                origin: operation.origin,
                sequence: issued.sequence,
                latest: self.latest(operation.domain),
            })
            .collect();
        attachment_is_settled(&rows, &identity.boot_id, &identity.rt_op_id)
    }

    // formal: no decision — Store or borrow the original attachment field unchanged.
    pub fn latest_orders(&self) -> [(u64, u64); 2] {
        self.domains.each_ref().map(|scope| scope.latest)
    }

    // formal: blocked — Select the original pending stream across both domains. | Arc pointer identity | Pass actual pointer equality for Sandbox and Agent in the original order to attachment_open_domain. | attachment_order::actual_history_refuses_live_eviction_and_confirms_only_the_original_stream
    fn open_candidate(
        &self,
        stream: &Arc<std::sync::OnceLock<uuid::Uuid>>,
    ) -> Option<AttachmentDomain> {
        let sandbox = self
            .pending(AttachmentDomain::Sandbox)
            .is_some_and(|pending| Arc::ptr_eq(&pending.stream, stream));
        let agent = self
            .pending(AttachmentDomain::Agent)
            .is_some_and(|pending| Arc::ptr_eq(&pending.stream, stream));
        attachment_open_domain(sandbox, agent)
    }

    // formal: blocked — Admit confirmation only for the original pending stream and authority. | Arc identity and optional receipt custody | Apply attachment_confirmation_allowed before removing that pending receipt. | attachment_order::actual_history_refuses_live_eviction_and_confirms_only_the_original_stream
    pub fn confirm(
        &mut self,
        proof: &AttachmentReceipt,
    ) -> Option<(AttachmentDomain, AttachmentReceipt)> {
        let domain = self.open_candidate(&proof.stream)?;
        if !attachment_confirmation_allowed(
            self.pending(domain)?.identity.authority_fence,
            proof.identity.authority_fence,
        ) {
            return None;
        }
        let receipt = self.domains[domain as usize].pending.take()?;
        self.select(domain);
        Some((domain, receipt))
    }

    // formal: core — Apply the checked rule to the original attachment observations. | hosted_attachment_order_policy::attachment_renewal
    pub fn renew(&mut self, domain: AttachmentDomain, fence: u64) -> bool {
        let scope = &mut self.domains[domain as usize];
        let (advanced, authority) = attachment_renewal(fence, scope.authority);
        scope.authority = authority;
        advanced
    }

    // formal: blocked — Clear only the original recorded link invalidation. | Rust BTreeMap mutation | Apply attachment_invalidation_cleared to the actual taken value before clearing every issued mark. | attachment_order::actual_history_refuses_live_eviction_and_confirms_only_the_original_stream
    pub fn clear_invalidated_link(&mut self) {
        if attachment_invalidation_cleared(self.invalidated_link.take()) {
            for issued in self.issued.values_mut() {
                issued.invalidates_link = false;
            }
        }
    }
}
