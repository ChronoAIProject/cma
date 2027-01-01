use cma_notifications::{
    service::NotificationLink,
    triggers::{
        approval_copy_matches, approval_copy_owned, automatic_copy_source, automatic_text_parts,
        plan_automatic_copy, sandbox_copy_snapshot, AutomaticCopySource, AutomaticKind,
        DeletionPolicy, RetainedRuntime, TextPart,
    },
};
use layer2_core::{sandbox::AgentLogKind, AgentId, SandboxId, SubjectId};
use mongodb::{bson::Bson, ClientSession};

use crate::store::MongoSandboxStore;

// formal: blocked — Render only the notice action available for the exact owner and retained cause. | MongoDB snapshot and Notifications rules | Use the original kind, subject and resource. For an owned live Agent pass every pending request and the typed cause. For a Sandbox pass its exact owner, status and retained version. Keep the original inbox session and read order. | store::sandbox_mongo_integration_tests::agent_log_read_tests::bounded_window_tests::prepared::approvals::approval_suffix_stays_in_the_captured_snapshot_after_resolution
pub(super) async fn automatic(
    stores: &MongoSandboxStore,
    subject: &SubjectId,
    kind: &str,
    object: &str,
    cause: &Bson,
    session: &mut ClientSession,
) -> mongodb::error::Result<Option<(String, Option<NotificationLink>)>> {
    let unavailable = |_| mongodb::error::Error::custom("notification resource is unavailable");
    let source = automatic_copy_source(kind);
    if source == AutomaticCopySource::Agent {
        let id = AgentId(object.to_owned());
        let Some(agent) = stores
            .notification_agent(&id, session, false)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        if !approval_copy_owned(
            subject.as_str(),
            Some((agent.owner.as_str(), agent.deleted_at.is_some())),
        ) {
            return Ok(None);
        }
        let pending = stores
            .notification_approvals(&id, session)
            .await
            .map_err(unavailable)?;
        let requests = pending
            .iter()
            .map(|entry| match &entry.kind {
                AgentLogKind::ApprovalRequested { approval_id, .. } => Some(approval_id.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !approval_copy_matches(cause.as_str(), &requests) {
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

    if source == AutomaticCopySource::Usage {
        return Ok(render(
            AutomaticKind::CreditUsedUp,
            "",
            RetainedRuntime::Unavailable,
            NotificationLink::Usage,
        ));
    }

    let id = SandboxId(object.to_owned());
    let Some(sandbox) = stores
        .notification_sandbox(&id, session, false)
        .await
        .map_err(unavailable)?
    else {
        return Ok(None);
    };
    let snapshot = (
        sandbox.owner.as_str(),
        sandbox.status.as_str(),
        sandbox
            .retained_runtime_binding()
            .map(|binding| binding.runtime_version.as_str()),
    );
    let Some((kind, runtime, destination)) =
        sandbox_copy_snapshot(kind, subject.as_str(), id.as_str(), Some(snapshot))
    else {
        return Ok(None);
    };
    Ok(render(
        kind,
        &sandbox.name,
        runtime,
        NotificationLink::Sandbox(SandboxId(destination.to_owned())),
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
