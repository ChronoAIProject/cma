use super::super::lifecycle_tests;
use crate::hosted::live::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use crate::{AdapterError, SandboxAdapter};
use tokio::sync::mpsc;

#[tokio::test]
async fn v4_hosted_reconnect_requires_the_recorded_worktree() {
    let (adapter, backend, handle, receiver) = lifecycle_tests::fixture().await;
    adapter
        .bootstrap_runtime(
            &handle,
            &lifecycle_tests::bootstrap_request(&receiver, "fixture-attach"),
        )
        .await
        .unwrap();
    let (opened, _) = lifecycle_tests::open(&adapter, &handle, &receiver, "first").await;
    let (sibling, _) = lifecycle_tests::open(&adapter, &handle, &receiver, "sibling").await;
    let mut replay = lifecycle_tests::open_request(&receiver, "first");
    replay.authority_fence = 2;
    adapter.open_agent_complete(&handle, &replay).await.unwrap();
    let (updates, _receiver) = mpsc::channel(1);
    let conversation_id = opened.conversation_id.0.as_ref();
    let attach = |working_directory| {
        crate::AgentOpenRequest::new(
            "fixture-attach-first",
            crate::RuntimeOptions {
                working_directory,
                home_directory: opened.home.clone(),
                slot: opened.agent_id.clone(),
                ..Default::default()
            },
            Some(conversation_id.to_owned()),
        )
    };
    let wrong_cwd = attach(sibling.cwd);
    assert!(matches!(
        adapter
            .reconnect_agent(
                &handle,
                2,
                &wrong_cwd,
                wrong_cwd.options.permission,
                conversation_id,
                updates.clone()
            )
            .await,
        Err(AdapterError::Rejected(_))
    ));
    let identity = {
        let runtimes = backend.runtimes.lock().await;
        let agent = &runtimes[&handle].agents[&opened.agent_id];
        HostedAttachmentIdentity {
            runtime: handle.clone(),
            slot: opened.agent_id.clone(),
            authority_fence: agent.accepted_fence,
            boot_id: receiver.boot_id.clone(),
            rt_op_id: agent.rt_op_id.clone(),
            conversation_id: opened.conversation_id.clone(),
            stream_id: Some(agent.output_stream_id),
        }
    };
    let request = attach(opened.cwd);
    assert!(matches!(
        adapter
            .reconnect_agent(
                &handle,
                1,
                &request,
                request.options.permission,
                conversation_id,
                updates.clone()
            )
            .await,
        Err(AdapterError::StaleFence { current_fence: 2 })
    ));
    for wrong in [
        HostedAttachmentIdentity {
            runtime: crate::RuntimeHandle::new("other"),
            ..identity.clone()
        },
        HostedAttachmentIdentity {
            slot: sibling.agent_id,
            ..identity.clone()
        },
        HostedAttachmentIdentity {
            authority_fence: 3,
            ..identity.clone()
        },
        HostedAttachmentIdentity {
            authority_fence: 0,
            ..identity.clone()
        },
        HostedAttachmentIdentity {
            boot_id: "d".repeat(32),
            ..identity.clone()
        },
        HostedAttachmentIdentity {
            rt_op_id: "e".repeat(64),
            ..identity.clone()
        },
        HostedAttachmentIdentity {
            conversation_id: crate::ConversationId::new("other"),
            ..identity.clone()
        },
        HostedAttachmentIdentity {
            stream_id: Some(uuid::Uuid::nil()),
            ..identity.clone()
        },
    ] {
        let result = with_hosted_attachment_identity(
            wrong,
            adapter.reconnect_agent(
                &handle,
                3,
                &request,
                request.options.permission,
                conversation_id,
                updates.clone(),
            ),
        )
        .await;
        assert!(matches!(result, Err(AdapterError::Rejected(_))));
        assert_eq!(
            backend.runtimes.lock().await[&handle].agents[&opened.agent_id].connection_fence,
            0
        );
    }
    let channel = with_hosted_attachment_identity(
        identity.clone(),
        adapter.reconnect_agent(
            &handle,
            3,
            &request,
            request.options.permission,
            conversation_id,
            updates.clone(),
        ),
    )
    .await
    .unwrap();
    assert_eq!(channel.conversation_id.as_deref(), Some(conversation_id));
    replay.authority_fence = 4;
    let receipt = adapter.open_agent_complete(&handle, &replay).await.unwrap();
    assert_eq!(receipt.authority_fence, 4);
    let (replacement, _replacement_rx) = mpsc::channel(1);
    assert!(with_hosted_attachment_identity(
        HostedAttachmentIdentity {
            authority_fence: 3,
            ..identity.clone()
        },
        adapter.reconnect_agent(
            &handle,
            4,
            &request,
            request.options.permission,
            conversation_id,
            replacement.clone()
        ),
    )
    .await
    .is_err());
    assert!(
        backend.runtimes.lock().await[&handle].agents[&opened.agent_id]
            .updates
            .same_channel(&updates)
    );
    with_hosted_attachment_identity(
        HostedAttachmentIdentity {
            authority_fence: receipt.authority_fence,
            ..identity
        },
        adapter.reconnect_agent(
            &handle,
            4,
            &request,
            request.options.permission,
            conversation_id,
            replacement.clone(),
        ),
    )
    .await
    .unwrap();
    assert!(
        backend.runtimes.lock().await[&handle].agents[&opened.agent_id]
            .updates
            .same_channel(&replacement)
    );
    assert_eq!(backend.snapshot(&handle).await.unwrap().agents.len(), 2);
}
