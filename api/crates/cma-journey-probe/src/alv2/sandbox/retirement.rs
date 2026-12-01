use super::{require, Elapsed, Evaluation, Finding, TimeWindow};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const RETIRING_RESPONSE_LIMIT: Duration = Duration::from_millis(50);
const FULL_LIMIT: Duration = Duration::from_secs(25);
const OUTBOX_AGE: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug)]
pub struct RetirementEvents {
    pub dispatch: TimeWindow,
    pub seal: TimeWindow,
    pub retiring_response: TimeWindow,
    pub pods_absent: TimeWindow,
    pub pvc_released: TimeWindow,
    pub external_settled: TimeWindow,
    pub retired_commit: TimeWindow,
    pub retired_observed: TimeWindow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetirementTimes {
    /// Conservative upper bound from dispatch through client-observed Retiring.
    pub api: Duration,
    /// Conservative upper bound from dispatch through independently confirmed closure.
    pub full: Duration,
}

impl RetirementEvents {
    pub fn measure(self) -> Result<RetirementTimes, Finding> {
        self.seal
            .before(self.retiring_response, false, "retiring_after_seal")?;
        self.seal
            .before(self.retired_commit, false, "retired_after_seal")?;
        self.pods_absent
            .before(self.pvc_released, false, "pod_absence_before_pvc_release")?;
        self.pvc_released
            .before(self.retired_commit, false, "pvc_release_before_retired")?;
        self.external_settled.before(
            self.retired_commit,
            false,
            "external_settled_before_retired",
        )?;
        self.retired_commit.before(
            self.retired_observed,
            false,
            "retired_commit_before_observed",
        )?;
        Ok(RetirementTimes {
            api: self
                .dispatch
                .elapsed_upper(self.retiring_response, "retire_api_clock")?,
            full: self
                .dispatch
                .elapsed_upper(self.retired_observed, "retire_full_clock")?,
        })
    }
}

impl RetirementTimes {
    pub fn check_predecessor_case(self) -> Evaluation {
        require(
            self.api < RETIRING_RESPONSE_LIMIT,
            "retire_fault_acceptance_lt_50ms",
        )?;
        require(self.full <= FULL_LIMIT, "retire_fault_full_le_25s")
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DebtKind {
    CredentialRevoke,
    ChannelUnbind,
    HomeStorageRelease,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Debt<'a> {
    pub owner: &'a str,
    pub kind: DebtKind,
    pub target: &'a str,
}

pub type Debts<'a> = BTreeMap<&'a str, Debt<'a>>;

#[derive(Debug)]
pub struct Retirement<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub predecessor: &'a str,
    pub expected_children: BTreeSet<&'a str>,
    pub sealed_children: BTreeSet<&'a str>,
    pub slot_released_in_seal: bool,
    pub commands_and_triggers_terminal_in_seal: bool,
    pub runtime_rpc_before_seal: u64,
    /// Authoritative expected set independently derived from the original inventory.
    pub expected_debts: Debts<'a>,
    pub sealed_debts: Debts<'a>,
    pub settled_debts: Debts<'a>,
    pub original_pvc: &'a str,
    pub released_pvc: &'a str,
    pub remaining_owned_resources: BTreeSet<&'a str>,
    pub remaining_original_keys: BTreeSet<&'a str>,
    pub remaining_old_bindings: BTreeSet<&'a str>,
    pub terminal_retired: bool,
    pub events: RetirementEvents,
}

pub fn check_retirement(
    observation: &Retirement<'_>,
    expected_predecessor: &str,
    designated_fault: bool,
) -> Result<RetirementTimes, Finding> {
    require(
        observation.predecessor == expected_predecessor,
        "retirement_exact_predecessor",
    )?;
    require(
        observation.slot_released_in_seal
            && observation.runtime_rpc_before_seal == 0
            && observation.sealed_children == observation.expected_children
            && observation.commands_and_triggers_terminal_in_seal,
        "retirement_atomic_local_seal",
    )?;
    let groups: BTreeSet<_> = observation
        .expected_debts
        .values()
        .map(|debt| debt.kind)
        .collect();
    require(
        groups
            == BTreeSet::from([
                DebtKind::CredentialRevoke,
                DebtKind::ChannelUnbind,
                DebtKind::HomeStorageRelease,
            ])
            && observation
                .expected_debts
                .values()
                .all(|debt| debt.owner == observation.owner)
            && observation.sealed_debts == observation.expected_debts
            && observation.settled_debts == observation.expected_debts,
        "retirement_exact_external_debts",
    )?;
    require(
        observation.released_pvc == observation.original_pvc
            && observation.remaining_owned_resources.is_empty()
            && observation.remaining_original_keys.is_empty()
            && observation.remaining_old_bindings.is_empty()
            && observation.terminal_retired,
        "retirement_exact_finality",
    )?;
    let times = observation.events.measure()?;
    if designated_fault {
        times.check_predecessor_case()?;
    }
    Ok(times)
}

#[derive(Debug)]
pub struct Recreation<'a> {
    pub owner: &'a str,
    pub replacement: &'a str,
    pub from_acceptance: Elapsed,
    pub offset_tolerance: Duration,
    pub admitted: bool,
    pub replacement_intact: bool,
}

pub fn check_recreation(retirement: &Retirement<'_>, observation: &Recreation<'_>) -> Evaluation {
    require(
        observation.owner == retirement.owner
            && observation.replacement != retirement.sandbox
            && observation.admitted
            && observation.replacement_intact,
        "retirement_same_owner_recreation",
    )?;
    let offset = Duration::from_millis(300);
    observation.from_acceptance.within(
        offset.saturating_sub(observation.offset_tolerance),
        offset.saturating_add(observation.offset_tolerance),
        "retirement_recreate_300ms",
    )
}

#[derive(Debug)]
pub struct SignedIngress<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub binding: &'a str,
    pub consumer: &'a str,
    pub signed_activity: &'a str,
    pub before_seal: TimeWindow,
    pub old_binding_inactive: bool,
    pub followup_delivery_count: u64,
}

pub fn check_signed_ingress(
    retirement: &Retirement<'_>,
    observation: &SignedIngress<'_>,
) -> Evaluation {
    require(
        observation.owner == retirement.owner
            && observation.sandbox == retirement.sandbox
            && retirement.expected_debts.values().any(|debt| {
                debt.kind == DebtKind::ChannelUnbind && debt.target == observation.binding
            })
            && !observation.consumer.is_empty()
            && !observation.signed_activity.is_empty()
            && observation.old_binding_inactive
            && observation.followup_delivery_count == 0,
        "retirement_exact_signed_ingress",
    )?;
    observation.before_seal.before(
        retirement.events.seal,
        false,
        "signed_ingress_before_retirement",
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogClass {
    OwnerScoped,
    Reference,
}

#[derive(Debug)]
pub struct Erasure<'a> {
    pub owner: &'a str,
    pub authorized_owner: &'a str,
    pub catalog: BTreeMap<&'a str, CatalogClass>,
    pub expected_owner_debts: Debts<'a>,
    pub settled_owner_debts: Debts<'a>,
    pub remaining_owner_rows: BTreeSet<&'a str>,
    pub preserved_reference_rows: bool,
    pub preserved_other_owners: bool,
    pub verified_closure: TimeWindow,
    pub erasure_committed: TimeWindow,
}

pub fn check_erasure(observation: &Erasure<'_>) -> Evaluation {
    require(
        observation.catalog.get("outbox_debts") == Some(&CatalogClass::OwnerScoped)
            && observation
                .catalog
                .get("agent_manager_lifecycle_migrations")
                == Some(&CatalogClass::Reference),
        "erasure_catalog_classes",
    )?;
    require(
        observation.owner == observation.authorized_owner
            && observation
                .expected_owner_debts
                .values()
                .all(|debt| debt.owner == observation.owner)
            && observation.settled_owner_debts == observation.expected_owner_debts
            && observation.remaining_owner_rows.is_empty()
            && observation.preserved_other_owners
            && observation.preserved_reference_rows,
        "erasure_exact_owner_closure",
    )?;
    observation.verified_closure.before(
        observation.erasure_committed,
        false,
        "erasure_closure_before_commit",
    )
}

#[derive(Debug)]
pub struct OutboxAlert<'a> {
    pub expected_debt: &'a str,
    pub at_threshold_age: Duration,
    pub firing_at_threshold: bool,
    pub older_age: Duration,
    pub continuously_over_threshold: Elapsed,
    pub firing_p1: bool,
    pub alert_source: &'a str,
    pub dead_letter_source: &'a str,
    pub reported_dead_letter: &'a str,
    pub terminal_debt: &'a str,
    pub dead_letter_observed: TimeWindow,
    pub terminal_observed: TimeWindow,
    pub settled_and_restored: bool,
}

pub fn check_outbox_alert(observation: &OutboxAlert<'_>) -> Evaluation {
    require(
        observation.at_threshold_age == OUTBOX_AGE
            && !observation.firing_at_threshold
            && observation.older_age > OUTBOX_AGE
            && observation.continuously_over_threshold.lower >= Duration::from_secs(60)
            && observation.firing_p1,
        "outbox_alert_strict_threshold_and_hold",
    )?;
    require(
        observation.alert_source != observation.dead_letter_source
            && observation.reported_dead_letter == observation.expected_debt
            && observation.terminal_debt == observation.expected_debt
            && observation.settled_and_restored,
        "outbox_independent_dead_letter_and_restoration",
    )?;
    observation.dead_letter_observed.before(
        observation.terminal_observed,
        false,
        "outbox_restore_after_dead_letter",
    )
}
