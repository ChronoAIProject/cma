//! Retirement observations reconstructed from a closed bundle.

use super::{
    require,
    timeline::{count_value, flag, id_value, nanos, point, single, Timeline},
    validate_imported_retirement_times, validate_recorded, Case, Debt, DebtKind, Debts, Finding,
    Observation, Operation, Recreation, Retirement, RetirementEvents, RetirementTimes,
    SignedIngress, TimeWindow,
};
use crate::alv2::types::{
    Domain, FactValue, FaultKind, Manifest, OperationResult, Source, Stage, SubjectRole,
};
use std::{collections::BTreeSet, path::Path};

const RUNNER: &[Source] = &[Source::Runner];
const MONGO: &[Source] = &[Source::MongoMajority];
const CHILD_STATES: [&str; 3] = ["agent_state", "workspace_state", "worktree_state"];

/// Verify a Retire case, including its predecessor, seal, external settlement,
/// physical finality and the variant-specific replacement or ingress witness.
pub fn validate_imported_retirement(
    case: &Case,
    manifest: &Manifest,
    result: &OperationResult,
    bundle_root: &Path,
) -> Vec<Finding> {
    match case.operation {
        Operation::Retire => {}
        // Neither the schema fact dictionary nor the operator receipt carries the
        // erasure catalog classes or the alert series these predicates need.
        Operation::EraseAccount => {
            return vec![Finding::Blocked("erasure_catalog_import_contract")]
        }
        Operation::ObserveOutbox => return vec![Finding::Blocked("outbox_alert_import_contract")],
        _ => return vec![Finding::Failed("retirement_case_identity")],
    }
    let times = match validate_imported_retirement_times(case, manifest, result, bundle_root) {
        Ok(times) => times,
        Err(finding) => return vec![finding],
    };
    let timeline = Timeline::new(manifest, result, bundle_root);
    match project(&timeline, manifest, case, times) {
        Ok(projection) => validate_recorded(
            case,
            result,
            Observation::Retire {
                retirement: &projection.retirement,
                unavailable_runtime: projection.unavailable_runtime,
                recreation: projection.recreation.as_ref(),
                signed_ingress: projection.signed_ingress.as_ref(),
            },
            false,
        ),
        Err(finding) => vec![finding],
    }
}

struct Projection<'a> {
    retirement: Retirement<'a>,
    unavailable_runtime: bool,
    recreation: Option<Recreation<'a>>,
    signed_ingress: Option<SignedIngress<'a>>,
}

/// Carry the pairwise-verified retirement order and recomputed client clocks
/// as ordinal windows for the shared retirement predicate.
fn ordered_events(times: RetirementTimes) -> Result<RetirementEvents, Finding> {
    let api = i128::from(
        u64::try_from(times.api.as_nanos()).map_err(|_| Finding::Failed("retire_api_clock"))?,
    );
    let full = i128::from(
        u64::try_from(times.full.as_nanos()).map_err(|_| Finding::Failed("retire_full_clock"))?,
    );
    if api < 2 {
        return Err(Finding::Blocked("retire_api_clock"));
    }
    if full < 4 {
        return Err(Finding::Blocked("retire_full_clock"));
    }
    Ok(RetirementEvents {
        dispatch: point(0)?,
        seal: point(1)?,
        retiring_response: point(api)?,
        pods_absent: point(1)?,
        pvc_released: point(2)?,
        external_settled: point(2)?,
        retired_commit: point(3)?,
        retired_observed: point(full)?,
    })
}

fn project<'a>(
    t: &Timeline<'a, '_>,
    manifest: &Manifest,
    case: &Case,
    times: RetirementTimes,
) -> Result<Projection<'a>, Finding> {
    let r = &t.records;
    let sandbox = t.primary()?;
    let owner = sandbox.owner_ref.as_str();
    let m_before = t.record(sandbox, Domain::M, Stage::Before)?;
    let m_seal = t.record(sandbox, Domain::M, Stage::Terminal)?;
    let m_settled = t.record(sandbox, Domain::M, Stage::Settled)?;
    require(
        r.id(m_seal, "sandbox_state")? == "retiring",
        "retirement_atomic_local_seal",
    )?;

    let mut expected_children = BTreeSet::new();
    for key in ["workspace_ids", "worktree_ids", "agent_ids"] {
        expected_children.extend(r.ids(m_before, key)?);
    }
    let mut sealed_children = BTreeSet::new();
    for child in t.subjects(SubjectRole::Child) {
        let resource = child.resource_ref.as_str();
        require(
            child.owner_ref == sandbox.owner_ref && expected_children.contains(resource),
            "retirement_child_identity",
        )?;
        let sealed = t.record(child, Domain::M, Stage::Terminal)?;
        let mut keys = CHILD_STATES
            .into_iter()
            .filter(|key| sealed.facts.contains_key(*key));
        let key = keys
            .next()
            .ok_or(Finding::Blocked("retirement_child_state"))?;
        require(keys.next().is_none(), "retirement_child_state")?;
        if matches!(r.id(sealed, key)?, "deleted" | "removed") {
            sealed_children.insert(resource);
        }
    }

    // Expected obligations derive from the original inventories, not from the
    // debt rows the seal happened to write.
    let n_before = t.record(sandbox, Domain::N, Stage::Before)?;
    let g_before = t.record(sandbox, Domain::G, Stage::Before)?;
    let k_before = t.record(sandbox, Domain::K, Stage::Before)?;
    let issuance = r.id(n_before, "original_issuance_ref")?;
    let bindings = r.ids(g_before, "active_binding_ids")?;
    let original_pvc = r.id(k_before, "pvc_ref")?;
    let debt = |kind, target| Debt {
        owner,
        kind,
        target,
    };
    let mut expected_debts = Debts::new();
    expected_debts.insert(issuance, debt(DebtKind::CredentialRevoke, issuance));
    for &binding in &bindings {
        expected_debts.insert(binding, debt(DebtKind::ChannelUnbind, binding));
    }
    expected_debts.insert(
        original_pvc,
        debt(DebtKind::HomeStorageRelease, original_pvc),
    );

    let sealed_ids = r.ids(m_seal, "expected_debt_ids")?;
    let sealed_debts = if sealed_ids.len() == expected_debts.len()
        && r.ids(m_seal, "unsettled_debt_ids")? == sealed_ids
    {
        expected_debts.clone()
    } else {
        Debts::new()
    };

    let n_settled = t.record(sandbox, Domain::N, Stage::Settled)?;
    let g_settled = t.record(sandbox, Domain::G, Stage::Settled)?;
    let k_settled = t.record(sandbox, Domain::K, Stage::Settled)?;
    let remaining_original_keys = r.ids(n_settled, "active_key_ids")?;
    let credential_settled = matches!(
        r.id(n_settled, "retirement_disposition")?,
        "Revoked" | "NoIssuance"
    ) && r.id(n_settled, "original_issuance_ref")? == issuance
        && !r.ids(n_settled, "retirement_receipt_ids")?.is_empty()
        && remaining_original_keys.is_empty();
    let settled_bindings = r.ids(g_settled, "active_binding_ids")?;
    let remaining_old_bindings: BTreeSet<_> =
        settled_bindings.intersection(&bindings).copied().collect();
    let channel_settled = remaining_old_bindings.is_empty()
        && r.ids(g_settled, "unbind_receipt_ids")?.len() >= bindings.len();
    let settled_pvcs = r.ids(k_settled, "pvc_ids")?;
    let home_released = !settled_pvcs.contains(original_pvc);
    let closed = r.ids(m_settled, "unsettled_debt_ids")?.is_empty()
        && r.ids(m_settled, "dead_letter_ids")?.is_empty();
    let settled_debts = expected_debts
        .iter()
        .filter(|(_, debt)| {
            closed
                && match debt.kind {
                    DebtKind::CredentialRevoke => credential_settled,
                    DebtKind::ChannelUnbind => channel_settled,
                    DebtKind::HomeStorageRelease => home_released,
                }
        })
        .map(|(id, debt)| (*id, *debt))
        .collect();

    let mut remaining_owned_resources = BTreeSet::new();
    for key in ["pod_ids", "claim_ids", "sandbox_crd_ids", "pvc_ids"] {
        remaining_owned_resources.extend(r.ids(k_settled, key)?);
    }
    let retirement = Retirement {
        sandbox: sandbox.resource_ref.as_str(),
        owner,
        predecessor: r.id(m_before, "sandbox_state")?,
        expected_children,
        sealed_children,
        slot_released_in_seal: flag(r, m_seal, "owner_slot_released")?,
        commands_and_triggers_terminal_in_seal: r.ids(m_seal, "unfinished_command_ids")?.is_empty()
            && r.ids(m_seal, "enabled_trigger_ids")?.is_empty(),
        runtime_rpc_before_seal: t.sample_count(
            "runtime_rpc_before_seal_count",
            &[
                Source::Runtime,
                Source::ServiceMetrics,
                Source::MongoMajority,
            ],
        )?,
        expected_debts,
        sealed_debts,
        settled_debts,
        original_pvc,
        released_pvc: if home_released {
            original_pvc
        } else {
            "retained"
        },
        remaining_owned_resources,
        remaining_original_keys,
        remaining_old_bindings,
        terminal_retired: r.id(m_settled, "sandbox_state")? == "retired",
        events: ordered_events(times)?,
    };

    let groups = |debts: &Debts<'_>| -> BTreeSet<DebtKind> {
        debts.values().map(|debt| debt.kind).collect()
    };
    for (key, expected) in [
        ("predecessor_state", id_value(retirement.predecessor)?),
        (
            "slot_released_in_seal",
            FactValue::Bool(retirement.slot_released_in_seal),
        ),
        (
            "expected_external_debt_group_count",
            count_value(groups(&retirement.expected_debts).len() as u64)?,
        ),
        (
            "settled_external_debt_group_count",
            count_value(groups(&retirement.settled_debts).len() as u64)?,
        ),
        (
            "terminal_retired",
            FactValue::Bool(retirement.terminal_retired),
        ),
        (
            "owned_pod_count",
            count_value(r.ids(k_settled, "pod_ids")?.len() as u64)?,
        ),
        ("owned_pvc_count", count_value(settled_pvcs.len() as u64)?),
        (
            "active_key_count",
            count_value(retirement.remaining_original_keys.len() as u64)?,
        ),
        (
            "remaining_binding_count",
            count_value(retirement.remaining_old_bindings.len() as u64)?,
        ),
    ] {
        t.summary(key, expected)?;
    }

    let recreation = if case.variant == "retire_immediate_recreate" {
        Some(recreation(t, manifest)?)
    } else {
        None
    };
    let signed_ingress = if case.variant == "retire_bound_sandbox" {
        Some(signed_ingress(t, &retirement)?)
    } else {
        None
    };
    Ok(Projection {
        unavailable_runtime: t.fault_on(FaultKind::RuntimeUnavailable, sandbox),
        retirement,
        recreation,
        signed_ingress,
    })
}

fn recreation<'a>(t: &Timeline<'a, '_>, manifest: &Manifest) -> Result<Recreation<'a>, Finding> {
    let r = &t.records;
    let replacement =
        t.single_subject(SubjectRole::Replacement, "retirement_replacement_witness")?;
    let accepted = t.event("api_return", RUNNER)?;
    let dispatched = t.event("recreate_dispatch", RUNNER)?;
    let from_acceptance = t.elapsed(accepted, dispatched, "retirement_recreate_300ms")?;
    t.measured("recreate_gap", accepted, dispatched)?;
    let plan = manifest
        .cases
        .iter()
        .find(|plan| plan.case_id == t.sample.case_id)
        .ok_or(Finding::Blocked("retirement_recreate_plan"))?;
    let tolerance = i128::try_from(plan.scenario_offset_tolerance_ns.get())
        .map_err(|_| Finding::Failed("retirement_recreate_300ms"))?;
    let admitted = t.record(replacement, Domain::M, Stage::Settled)?;
    let intact = t.record(replacement, Domain::M, Stage::Followup)?;
    let recreation = Recreation {
        owner: replacement.owner_ref.as_str(),
        replacement: replacement.resource_ref.as_str(),
        from_acceptance,
        offset_tolerance: nanos(tolerance, "retirement_recreate_300ms")?,
        admitted: matches!(r.id(admitted, "sandbox_state")?, "provisioning" | "active"),
        replacement_intact: r.id(intact, "sandbox_state")? == "active",
    };
    t.summary("replacement_admitted", FactValue::Bool(recreation.admitted))?;
    Ok(recreation)
}

fn signed_ingress<'a>(
    t: &Timeline<'a, '_>,
    retirement: &Retirement<'a>,
) -> Result<SignedIngress<'a>, Finding> {
    let r = &t.records;
    let sandbox = t.primary()?;
    let before = t.record(sandbox, Domain::G, Stage::Before)?;
    let followup = t.record(sandbox, Domain::G, Stage::Followup)?;
    let rule = "retirement_signed_ingress_witness";
    let binding = single(r.ids(before, "active_binding_ids")?, rule)?;
    let activity = t.event("signed_ingress_activity", &[Source::CmaegAudit])?;
    let seal = t.event("seal_commit", MONGO)?;
    t.ordered(activity, seal, "signed_ingress_before_retirement")?;
    let delivered = r.ids(before, "delivery_ids")?;
    let later = r
        .ids(followup, "delivery_ids")?
        .difference(&delivered)
        .count();
    Ok(SignedIngress {
        owner: retirement.owner,
        sandbox: sandbox.resource_ref.as_str(),
        binding,
        consumer: single(r.ids(before, "consumer_ids")?, rule)?,
        signed_activity: single(r.ids(before, "activity_ids")?, rule)?,
        // Ordered against the seal above; the seal window is ordinal 1.
        before_seal: TimeWindow::new(0, 0).ok_or(Finding::Failed(rule))?,
        old_binding_inactive: !r.ids(followup, "active_binding_ids")?.contains(binding)
            && !flag(r, followup, "old_target_active")?,
        followup_delivery_count: later as u64,
    })
}
