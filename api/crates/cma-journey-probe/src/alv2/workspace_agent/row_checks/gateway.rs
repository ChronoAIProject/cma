use super::*;

pub(super) fn gateway(e: &Evidence<'_>) -> Check {
    e.count_is("gateway_503_count", 0)?;
    e.flag_is("old_binding_active", false)?;
    let subject = e.subject(SubjectRole::Primary)?;
    let deletion = observe(subject.operation_ref.as_ref(), "bound_agent_deletion")?;
    actual::runner_event(e, "dispatch", deletion)?;
    require(
        e.interval("unbind", "dispatch", "gateway_finality")? <= 5_000_000_000,
        "gateway_unbind_cap",
    )?;
    let before = observe(
        e.record(SubjectRole::Primary, Domain::G, Stage::Before),
        "gateway_before",
    )?;
    let after = observe(
        e.record(SubjectRole::Primary, Domain::G, Stage::Settled),
        "gateway_settled",
    )?;
    verdict(
        reconcile::retained(before, after, &["connection_ids"]),
        "gateway_shared_connections",
    )?;
    let activity = observe(before.facts.get("activity_ids"), "gateway_activity_ids")?;
    require(
        matches!(&activity.value, FactValue::Array(ids) if !ids.is_empty()),
        "actual_signed_ingress",
    )?;
    let unbound = observe(e.boolean("unbind_completed"), "unbind_completed")?;
    let routed = observe(e.boolean("permitted_new_route"), "permitted_new_route")?;
    require(unbound || routed, "gateway_terminal_route")?;
    let active_before = ids(before, "active_binding_ids")?;
    let active_after = ids(after, "active_binding_ids")?;
    let ingress = e.event("signed_ingress_observed")?;
    require(
        ingress.witness.source == Source::CmaegAudit,
        "signed_ingress_source",
    )?;
    let target = observe(
        ingress.witness.artifact.locator.as_ref(),
        "gateway_binding_identity",
    )?;
    require(
        before.included_refs.contains(target),
        "gateway_binding_scope",
    )?;
    let followup = actual::primary(e, Domain::G, Stage::Followup)?;
    let ingress_scope = actual::tuple(before, "signed_ingress_scope")?;
    let [binding, consumer, activity] = ingress_scope.as_slice() else {
        return Err(Rejection::Contradicted("signed_ingress_scope"));
    };
    require(
        *binding == target
            && actual::ids(before, "consumer_ids")?.contains(consumer)
            && actual::ids(before, "activity_ids")?.contains(activity),
        "signed_ingress_scope",
    )?;
    actual::event_matches(e, "signed_ingress_observed", before, "signed_ingress_scope")?;
    let binding_finality = actual::tuple(after, "binding_finality")?;
    require(
        binding_finality == [target, deletion],
        "gateway_finality_scope",
    )?;
    actual::event_matches(e, "gateway_finality", after, "binding_finality")?;
    require(
        actual::number(after, "http_503_count")? == 0
            && actual::number(followup, "http_503_count")? == 0,
        "gateway_503_count",
    )?;
    let prior_consumers = actual::ids(before, "consumer_ids")?;
    let remaining_consumers = actual::ids(followup, "consumer_ids")?;
    require(
        !actual::ids(followup, "active_binding_ids")?.contains(target)
            && actual::ids(after, "active_binding_ids")?
                == actual::ids(followup, "active_binding_ids")?
            && actual::ids(before, "connection_ids")? == actual::ids(followup, "connection_ids")?
            && prior_consumers
                .difference(&remaining_consumers)
                .all(|id| id == consumer),
        "gateway_followup_scope",
    )?;
    let target = FactItem::Id(target.clone());
    require(
        active_before.contains(&target)
            && !active_after.contains(&target)
            && active_before
                .iter()
                .all(|binding| binding == &target || active_after.contains(binding)),
        "only_target_binding_changed",
    )?;
    if routed {
        let permitted = ids(after, "permitted_new_target_ids")?;
        let replacement = e.event("permitted_route_observed")?;
        require(
            replacement.witness.source == Source::CmaegAudit,
            "permitted_route_source",
        )?;
        let target = observe(
            replacement.witness.artifact.locator.as_ref(),
            "permitted_target_identity",
        )?;
        let target = FactItem::Id(target.clone());
        require(permitted.contains(&target), "permitted_gateway_replacement")?;
        gateway_binding_additions(active_before, active_after, Some(&target))
    } else {
        gateway_binding_additions(active_before, active_after, None)
    }
}

pub(in crate::alv2::workspace_agent) fn gateway_binding_additions(
    before: &[FactItem],
    after: &[FactItem],
    permitted_replacement: Option<&FactItem>,
) -> Check {
    let additions = after.iter().filter(|binding| !before.contains(binding));
    require(
        additions.eq(permitted_replacement),
        "unexpected_gateway_binding",
    )
}
