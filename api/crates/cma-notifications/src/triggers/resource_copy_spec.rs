verus! {
pub open spec fn automatic_copy_source_rule(kind: &str, source: AutomaticCopySource) -> bool {
    source == if kind@ == "agent_approval_needed"@ { AutomaticCopySource::Agent }
        else if kind@ == "credit_used_up"@ { AutomaticCopySource::Usage }
        else { AutomaticCopySource::Sandbox }
}

pub open spec fn approval_copy_owner_rule(subject: &str, observed: Option<(&str, bool)>, allowed: bool) -> bool {
    allowed <==> (observed matches Some((owner, deleted)) && subject@ == owner@ && !deleted)
}

pub open spec fn approval_copy_same_request(cause: &str, entry: Option<&str>) -> bool {
    entry matches Some(id) && cause@ == id@
}

pub open spec fn approval_copy_matches_rule(cause: Option<&str>, pending: Seq<Option<&str>>, matched: bool) -> bool {
    matched <==> (cause matches Some(id) && exists |i: int| 0 <= i < pending.len()
        && approval_copy_same_request(id, #[trigger] pending[i]))
}

pub open spec fn sandbox_copy_snapshot_rule<'a>(
    kind: &str, recipient: &str, resource: &'a str, observed: Option<(&str, &str, Option<&'a str>)>,
    plan: Option<(AutomaticKind, RetainedRuntime<'a>, &'a str)>,
) -> bool {
    let expected = match observed {
        Some((owner, status, version)) if recipient@ == owner@ => {
            let paused = status@ == "paused"@;
            let active = status@ == "active"@;
            let action = if kind@ == "sandbox_paused"@ && paused { Some(AutomaticKind::SandboxPaused) }
                else if kind@ == "sandbox_runtime_update_finished"@ && (active || paused) {
                    Some(AutomaticKind::RuntimeUpdateFinished)
                } else if kind@ == "sandbox_runtime_update_failed"@ && (active || paused) {
                    Some(AutomaticKind::RuntimeUpdateFailed)
                } else { None };
            let runtime = match version {
                Some(version) if paused => RetainedRuntime::Paused { version },
                Some(version) => RetainedRuntime::Running { version },
                None => RetainedRuntime::Unavailable,
            };
            match action { Some(action) => Some((action, runtime, resource)), None => None }
        },
        _ => None,
    };
    plan == expected
}
}
