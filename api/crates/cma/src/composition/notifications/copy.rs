use cma_notifications::{
    service::NotificationLink,
    triggers::{
        automatic_text_parts, plan_automatic_copy, AutomaticKind, DeletionPolicy, RetainedRuntime,
        TextPart,
    },
};
use layer2_core::{
    sandbox::{AgentLogKind, SandboxStatus},
    AgentId, SandboxId, SubjectId,
};
use mongodb::{bson::Bson, ClientSession};

use crate::store::MongoSandboxStore;

// formal: blocked — Render only the notice action available for the exact owner and retained cause. | MongoDB snapshot and Notifications rule | Read the supplied resource and pending approvals in the inbox session, then apply the typed copy and destination rules. | store::sandbox_mongo_integration_tests::agent_log_read_tests::bounded_window_tests::prepared::approvals::approval_suffix_stays_in_the_captured_snapshot_after_resolution
pub(super) async fn automatic(
    stores: &MongoSandboxStore,
    subject: &SubjectId,
    kind: &str,
    object: &str,
    cause: &Bson,
    session: &mut ClientSession,
) -> mongodb::error::Result<Option<(String, Option<NotificationLink>)>> {
    let unavailable = |_| mongodb::error::Error::custom("notification resource is unavailable");
    if kind == "agent_approval_needed" {
        let id = AgentId(object.to_owned());
        let Some(agent) = stores
            .notification_agent(&id, session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        if &agent.owner != subject || agent.deleted_at.is_some() {
            return Ok(None);
        }
        let pending = stores
            .notification_approvals(&id, session)
            .await
            .map_err(unavailable)?;
        let Some(cause) = cause.as_str() else {
            return Ok(None);
        };
        if !pending.iter().any(|entry| {
            matches!(&entry.kind,
            AgentLogKind::ApprovalRequested { approval_id, .. } if approval_id == cause)
        }) {
            return Ok(None);
        }
        let name = agent
            .title
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Untitled agent");
        return Ok(render(
            AutomaticKind::AgentApprovalNeeded,
            name,
            RetainedRuntime::Unavailable,
            NotificationLink::Agent(id),
        ));
    }

    if kind == "credit_used_up" {
        return Ok(render(
            AutomaticKind::CreditUsedUp,
            "",
            RetainedRuntime::Unavailable,
            NotificationLink::Usage,
        ));
    }

    let id = SandboxId(object.to_owned());
    let Some(sandbox) = stores
        .notification_sandbox(&id, session)
        .await
        .map_err(unavailable)?
    else {
        return Ok(None);
    };
    if &sandbox.owner != subject {
        return Ok(None);
    }
    let live = matches!(
        sandbox.status,
        SandboxStatus::Active | SandboxStatus::Paused
    );
    let paused = sandbox.status == SandboxStatus::Paused;
    let kind = match kind {
        "sandbox_paused" if paused => AutomaticKind::SandboxPaused,
        "sandbox_runtime_update_finished" if live => AutomaticKind::RuntimeUpdateFinished,
        "sandbox_runtime_update_failed" if live => AutomaticKind::RuntimeUpdateFailed,
        _ => return Ok(None),
    };
    let runtime = match (sandbox.retained_runtime_binding(), sandbox.status) {
        (Some(binding), SandboxStatus::Active) => RetainedRuntime::Running {
            version: &binding.runtime_version,
        },
        (Some(binding), SandboxStatus::Paused) => RetainedRuntime::Paused {
            version: &binding.runtime_version,
        },
        _ => RetainedRuntime::Unavailable,
    };
    Ok(render(
        kind,
        &sandbox.name,
        runtime,
        NotificationLink::Sandbox(id),
    ))
}

// formal: blocked — Render the selected notice and its typed destination. | Notifications copy rules and String assembly | Use plan_automatic_copy and automatic_text_parts on the supplied kind, name and runtime with deletion disabled. | composition::notifications::routes::copy::tests::render_keeps_the_exact_runtime_copy_and_destination
fn render(
    kind: AutomaticKind,
    name: &str,
    runtime: RetainedRuntime<'_>,
    destination: NotificationLink,
) -> Option<(String, Option<NotificationLink>)> {
    let copy = plan_automatic_copy(kind, DeletionPolicy::Off, runtime)?;
    let mut text = String::new();
    for part in automatic_text_parts(copy, name) {
        match part {
            TextPart::Text(part) => text.push_str(part),
            TextPart::DeletionDate(_) => return None,
        }
    }
    Some((text, Some(destination)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_keeps_the_exact_runtime_copy_and_destination() {
        let destination = NotificationLink::Sandbox(SandboxId("sbx_notice".into()));
        for (runtime, suffix) in [
            (RetainedRuntime::Running { version: "v7" }, "running"),
            (RetainedRuntime::Paused { version: "v7" }, "paused"),
        ] {
            assert_eq!(
                render(
                    AutomaticKind::RuntimeUpdateFailed,
                    "Example",
                    runtime,
                    destination.clone(),
                ),
                Some((
                    format!("The runtime update for Sandbox Example failed. It is now on v7 and is {suffix}."),
                    Some(destination.clone()),
                ))
            );
        }
        assert_eq!(
            render(
                AutomaticKind::RuntimeUpdateFailed,
                "Example",
                RetainedRuntime::Unavailable,
                destination,
            ),
            None
        );
    }
}
