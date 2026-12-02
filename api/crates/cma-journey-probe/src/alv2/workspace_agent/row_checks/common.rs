use super::*;

pub(super) fn authority_state(e: &Evidence<'_>, field: &'static str, expected: &str) -> Check {
    let record = observe(
        e.record(SubjectRole::Primary, Domain::M, Stage::Settled),
        field,
    )?;
    let state = observe(record.facts.get(field), field)?;
    require(
        matches!(&state.value, FactValue::Id(value) if value.as_str() == expected),
        field,
    )
}

pub(super) fn ids<'a>(
    record: &'a Reconcile,
    key: &'static str,
) -> Result<&'a [FactItem], Rejection> {
    match observe(record.facts.get(key), key)?.value {
        FactValue::Array(ref items) if items.iter().all(|item| matches!(item, FactItem::Id(_))) => {
            Ok(items)
        }
        _ => Err(Rejection::Contradicted(key)),
    }
}

pub(super) fn physical_before_terminal(e: &Evidence<'_>) -> Check {
    let observed = e.event("physical_quiescence")?;
    let terminal = e.event("terminal")?;
    require(
        matches!(
            observed.witness.source,
            Source::Runtime | Source::K8sOperator
        ) && terminal.witness.source == Source::MongoMajority,
        "physical_terminal_sources",
    )?;
    let ordered = sample_latency(&observed.at, &terminal.at, e.clocks)
        .map_err(|_| Rejection::Contradicted("physical_before_terminal"))?;
    verdict(ordered.strictly_ordered(), "physical_before_terminal")
}

pub(super) fn rollback_order(e: &Evidence<'_>) -> Check {
    verdict(
        reconcile::rollback_order(
            e.event("rollback_entered")?,
            e.event("physical_quiescence")?,
            e.event("rollback_commit")?,
            e.clocks,
        ),
        "rollback_order",
    )
}

pub(super) fn replay(e: &Evidence<'_>) -> Check {
    for key in [
        "same_logical_identity",
        "original_deadline_preserved",
        "terminal_receipt_identical",
    ] {
        e.flag_is(key, true)?;
    }
    for key in [
        "duplicate_effect_count",
        "receipt_state_regressions",
        "unauthorized_state_mutation_count",
    ] {
        e.count_is(key, 0)?;
    }
    let attempts = &e.result.sample.attempts;
    let first = observe(attempts.first(), "initial_attempt")?;
    let receipt = observe(first.request_sha256.as_ref(), "original_request_sha256")?;
    let repeated = attempts
        .iter()
        .filter(|attempt| attempt.request_sha256.as_ref() == Some(receipt));
    require(repeated.count() >= 2, "same_fingerprint_replay")
}
