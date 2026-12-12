//! Receipt fences belong to the runtime mutation scope. Only the local first
//! issue sequence spans both scopes for one (runtime, slot) attachment.
use super::{binding::ATTACHMENT_OPERATION_HISTORY, Arc, AttachmentReceipt, BTreeMap};

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum AttachmentDomain {
    Agent,
    Sandbox,
}

impl AttachmentDomain {
    pub(super) fn other(self) -> Self {
        match self {
            Self::Agent => Self::Sandbox,
            Self::Sandbox => Self::Agent,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct LinkAuthority {
    pub(super) fence: u64,
    pub(super) receipt_domain: Option<AttachmentDomain>,
}

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct AttachmentOperation {
    pub(super) domain: AttachmentDomain,
    pub(super) origin: u64,
    pub(super) boot: String,
    pub(super) operation: String,
}

#[derive(Default)]
struct DomainOrder {
    latest: (u64, u64),
    authority: u64,
    foreign_sequence: u64,
    forgotten_through: u64,
    pending: Option<AttachmentReceipt>,
}

#[derive(Default)]
pub(super) struct AttachmentOrder {
    domains: [DomainOrder; 2],
    // Retained through Purge so a delayed reply cannot republish that slot.
    pub(super) accepted: Option<(u64, u64)>,
    pub(super) selected_domain: Option<AttachmentDomain>,
    pub(super) invalidated_link: Option<u64>,
    pub(super) issued: BTreeMap<AttachmentOperation, IssuedAttachmentOrder>,
}

pub(super) struct IssuedAttachmentOrder {
    pub(super) sequence: u64,
    pub(super) retried: bool,
    active: std::sync::Weak<()>,
    pub(super) invalidates_link: bool,
}

impl AttachmentOrder {
    pub(super) fn can_issue(&self, key: &AttachmentOperation) -> bool {
        let scope = &self.domains[key.domain as usize];
        key.origin < scope.latest.0
            || self.issued.contains_key(key)
            || (key.origin > scope.forgotten_through
                && (self.issued.len() < ATTACHMENT_OPERATION_HISTORY
                    || self.eviction_candidate(key).is_some()))
    }

    fn eviction_candidate(&self, next: &AttachmentOperation) -> Option<&AttachmentOperation> {
        self.issued
            .iter()
            .filter(|(key, issued)| {
                (key.domain != next.domain || key.origin < next.origin)
                    && self.accepted != Some((key.origin, issued.sequence))
                    && (self.pending(key.domain).is_none()
                        || self.latest(key.domain) != (key.origin, issued.sequence))
                    && issued.active.strong_count() == 0
                    && !issued.invalidates_link
            })
            .min_by_key(|(key, issued)| (key.domain != next.domain, key.origin, issued.sequence))
            .map(|(key, _)| key)
    }

    pub(super) fn issue(
        &mut self,
        key: AttachmentOperation,
        sequence: u64,
    ) -> Option<(u64, Arc<()>)> {
        if let Some(issued) = self.issued.get_mut(&key) {
            issued.retried = true;
            let active = issued.active.upgrade().unwrap_or_else(|| Arc::new(()));
            issued.active = Arc::downgrade(&active);
            return Some((issued.sequence, active));
        }
        if key.origin < self.domains[key.domain as usize].latest.0 {
            return None;
        }
        if self.issued.len() == ATTACHMENT_OPERATION_HISTORY {
            let oldest = self
                .eviction_candidate(&key)
                .expect("admitted history has room")
                .clone();
            let scope = &mut self.domains[oldest.domain as usize];
            scope.forgotten_through = scope.forgotten_through.max(oldest.origin);
            self.issued.remove(&oldest);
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

    pub(super) fn has_forgotten_operations(&self) -> bool {
        self.domains
            .iter()
            .any(|scope| scope.forgotten_through != 0)
    }

    pub(super) fn superseded(&self, domain: AttachmentDomain, order: (u64, u64)) -> bool {
        let scope = &self.domains[domain as usize];
        order < scope.latest || order.1 <= scope.foreign_sequence
    }

    pub(super) fn advance(
        &mut self,
        operation: &AttachmentOperation,
        order: (u64, u64),
        fence: u64,
    ) -> bool {
        let scope = &mut self.domains[operation.domain as usize];
        if order <= scope.latest || fence < scope.authority {
            return false;
        }
        scope.pending = None;
        scope.latest = order;
        scope.authority = fence;
        // A late receipt can advance its own domain without publishing across
        // a later selection in the other domain.
        let superseded = order.1 <= scope.foreign_sequence;
        self.issued.retain(|key, issued| {
            key.domain != operation.domain
                || key.origin >= order.0
                || issued.invalidates_link
                || self.accepted == Some((key.origin, issued.sequence))
        });
        !superseded
    }

    pub(super) fn select(&mut self, domain: AttachmentDomain) {
        let order = self.domains[domain as usize].latest;
        self.selected_domain = Some(domain);
        self.accepted = Some(order);
        let other = &mut self.domains[domain.other() as usize];
        other.foreign_sequence = other.foreign_sequence.max(order.1);
        if other.latest.1 <= other.foreign_sequence {
            other.pending = None;
        }
    }

    pub(super) fn pending(&self, domain: AttachmentDomain) -> Option<&AttachmentReceipt> {
        self.domains[domain as usize].pending.as_ref()
    }

    pub(super) fn remember_pending(
        &mut self,
        domain: AttachmentDomain,
        receipt: AttachmentReceipt,
    ) {
        self.domains[domain as usize].pending = Some(receipt);
    }

    pub(super) fn raise_pending_authority(&mut self, domain: AttachmentDomain, fence: u64) {
        self.domains[domain as usize]
            .pending
            .as_mut()
            .unwrap()
            .identity
            .authority_fence = fence;
    }

    pub(super) fn latest(&self, domain: AttachmentDomain) -> (u64, u64) {
        self.domains[domain as usize].latest
    }

    pub(super) fn open_candidate(
        &self,
        stream: &Arc<std::sync::OnceLock<uuid::Uuid>>,
    ) -> Option<AttachmentDomain> {
        [AttachmentDomain::Sandbox, AttachmentDomain::Agent]
            .into_iter()
            .find(|domain| {
                self.pending(*domain)
                    .is_some_and(|pending| Arc::ptr_eq(&pending.stream, stream))
            })
    }

    pub(super) fn confirm(
        &mut self,
        stream: &Arc<std::sync::OnceLock<uuid::Uuid>>,
    ) -> Option<(AttachmentDomain, AttachmentReceipt)> {
        let domain = self.open_candidate(stream)?;
        let receipt = self.domains[domain as usize].pending.take()?;
        self.select(domain);
        Some((domain, receipt))
    }

    pub(super) fn renew(&mut self, domain: AttachmentDomain, fence: u64) -> bool {
        let scope = &mut self.domains[domain as usize];
        let advanced = fence > scope.authority;
        scope.authority = scope.authority.max(fence);
        advanced
    }

    pub(super) fn clear_invalidated_link(&mut self) {
        if self.invalidated_link.take().is_some() {
            self.issued.retain(|key, issued| {
                issued.invalidates_link = false;
                key.origin >= self.domains[key.domain as usize].latest.0
                    || self.accepted == Some((key.origin, issued.sequence))
            });
        }
    }
}

impl super::TransportState {
    pub(super) fn needs_attachment_proof(
        &self,
        key: &(crate::RuntimeHandle, crate::AgentSlot),
        domain: AttachmentDomain,
    ) -> bool {
        let selected = self
            .attachment_order
            .get(key)
            .and_then(|order| order.selected_domain);
        selected.is_some_and(|current| current != domain)
            || (selected.is_none() && self.attachment_receipts.contains_key(key))
            || self.links.get(key).is_some_and(|link| {
                link.authority
                    .and_then(|authority| authority.receipt_domain)
                    != Some(domain)
            })
    }
}
