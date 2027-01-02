verus! {

pub open spec fn account_reference_route_rule(collection: &str, route: ContentRoute) -> bool {
    let name = collection@;
    match route {
        ContentRoute::Gate => name == "agent_log_gates"@,
        ContentRoute::Document => name == "cma_document_artifacts"@,
        ContentRoute::Share => name == "resource_shares"@,
        ContentRoute::ShareReceipt => name == "resource_share_commands"@,
        ContentRoute::TriggerRevision => name == "trigger_definition_revisions"@,
        ContentRoute::Settings => name == "platform_settings"@,
        ContentRoute::Unchanged => name != "agent_log_gates"@ && name != "cma_document_artifacts"@
            && name != "resource_shares"@ && name != "resource_share_commands"@
            && name != "trigger_definition_revisions"@ && name != "platform_settings"@,
    }
}

pub open spec fn account_share_mentions_rule(accepted: bool, audience: bool, found: bool) -> bool {
    found <==> (accepted || audience)
}

pub open spec fn account_document_mentions_rule(
    recipients: bool, shares: bool, comments: bool, receipts: bool, found: bool,
) -> bool {
    !found <==> (!recipients && !shares && !comments && !receipts)
}

pub open spec fn account_keep_reference_rule(in_cohort: bool, keep: bool) -> bool {
    keep <==> !in_cohort
}

pub open spec fn account_budget_redaction_rule(
    was_enabled: bool, removed: bool, default_policy: bool, remaining: usize, enabled: bool,
) -> bool {
    !enabled <==> (!was_enabled || (removed && !default_policy && remaining == 0))
}

pub open spec fn account_settings_attribution_rule(
    field: &str, actor: bool, changed_owners: bool, changed_spend: bool, remove: bool,
) -> bool {
    let exempt = !actor
        && (field@ != "owner_overrides"@ || !changed_owners)
        && (field@ != "spend_controls"@ || !changed_spend);
    remove <==> !exempt
}

pub open spec fn account_observed_content_route_rule(
    route: ContentRoute, matched: bool, selected: ContentRoute,
) -> bool {
    match route {
        ContentRoute::Gate => selected is Gate,
        _ => selected == if matched { route } else { ContentRoute::Unchanged },
    }
}

}
