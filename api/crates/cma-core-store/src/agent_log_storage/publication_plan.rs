//! Capacity and permission decisions for a bounded Agent log publication.

/// Permission is resolved from durable gate/admission evidence before planning.
/// Terminal publications cannot turn a normal permit into cleanup-only rolls.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RolloverPermission {
    Closed,
    Normal,
    LegacyRecovery,
    SegmentedRecovery,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    Legacy,
    Segmented,
}

pub struct RolloverFacts {
    pub source: SourceFormat,
    pub permission: RolloverPermission,
    pub whole_fits: bool,
    pub legacy_full: bool,
    pub active_fits: bool,
    pub batch_empty: bool,
    pub active_empty: bool,
    pub terminal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RolloverDecision {
    Keep,
    Seal,
    Closed,
    Capacity,
    Corrupt,
}

/// Resolve the disposition before any head or seal is constructed.
pub fn choose_rollover(facts: RolloverFacts) -> RolloverDecision {
    let legacy = facts.source == SourceFormat::Legacy;
    if legacy && facts.permission == RolloverPermission::Closed {
        return RolloverDecision::Closed;
    }
    if !facts.whole_fits {
        return RolloverDecision::Capacity;
    }

    let full_legacy = legacy && facts.legacy_full;
    let recovery = matches!(
        facts.permission,
        RolloverPermission::LegacyRecovery | RolloverPermission::SegmentedRecovery
    );
    let overflows = !facts.batch_empty && !facts.active_fits;
    let rollover = full_legacy || recovery || overflows;
    if recovery && (!facts.batch_empty || facts.terminal) {
        return RolloverDecision::Corrupt;
    }
    if rollover && (facts.active_empty || (!legacy && facts.terminal)) {
        return RolloverDecision::Capacity;
    }
    if rollover && facts.permission == RolloverPermission::Closed {
        return RolloverDecision::Closed;
    }
    if rollover {
        RolloverDecision::Seal
    } else {
        RolloverDecision::Keep
    }
}

pub fn fits_capacity(current: (i64, i64), batch: (i64, i64), limits: (i64, i64)) -> bool {
    current
        .0
        .checked_add(batch.0)
        .is_some_and(|count| count <= limits.0)
        && current
            .1
            .checked_add(batch.1)
            .is_some_and(|bytes| bytes <= limits.1)
}
