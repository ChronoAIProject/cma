use super::*;
use std::{io::Write, sync::Mutex};

#[path = "read_timings/privacy.rs"]
mod privacy;

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);
impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Output {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test]
async fn file_read_timings_are_opt_in_correlated_and_do_not_log_private_data() {
    let (service, _, owner) = fixture().await;
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(output.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let id = AgentId("agt_test".into());
    service
        .read(
            &owner.caller,
            Some(&owner),
            None,
            &id,
            "private-file.txt",
            1024,
        )
        .await
        .unwrap();
    assert!(!String::from_utf8(output.0.lock().unwrap().clone())
        .unwrap()
        .contains("agent file read phase"));
    output.0.lock().unwrap().clear();
    let service = service.with_read_timings(true);
    let diagnostic = crate::diagnostic_context::DiagnosticContext {
        route: "GET /api/v1/agents/{id}/files/content".into(),
        request_hash: "opaque-test-hash".into(),
        ..Default::default()
    };
    diagnostic
        .scope(async {
            service
                .read(
                    &owner.caller,
                    Some(&owner),
                    None,
                    &id,
                    "private-file.txt",
                    1024,
                )
                .await
                .unwrap();
            let stranger = context("private-stranger");
            assert!(service
                .read(
                    &stranger.caller,
                    Some(&stranger),
                    None,
                    &id,
                    "private-file.txt",
                    1024
                )
                .await
                .is_err());
        })
        .await;
    let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    let phases = logs
        .lines()
        .filter(|line| line.contains("agent file read phase"))
        .collect::<Vec<_>>();
    assert_eq!(phases.len(), 3, "{logs}");
    assert_eq!(
        phases
            .iter()
            .filter(|line| line.contains("outcome=\"error\""))
            .count(),
        1
    );
    assert!(phases
        .iter()
        .any(|line| line.contains("phase=\"final_fence\"")));
    for phase in phases {
        assert!(phase.contains("opaque-test-hash"));
        assert!(phase.contains("elapsed_us="));
        assert!(!phase.contains("private-"));
        assert!(!phase.contains("agt_test"));
    }
}

#[derive(Default)]
struct HeldMembership {
    entered: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl OrganizationAuthority for HeldMembership {
    async fn organization_context(
        &self,
        caller: &Caller,
        credential: &str,
        organization: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        if caller.subject.as_str() == "reader" {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        OrganizationAdmin
            .organization_context(caller, credential, organization)
            .await
    }

    async fn organization_choices(
        &self,
        caller: &Caller,
        credential: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        OrganizationAdmin
            .organization_choices(caller, credential)
            .await
    }
}

#[tokio::test]
async fn runtime_policy_preserves_file_read_timing_through_a_flip() {
    use cma_runtime_policy::{
        RegistryV1, Revision, RuntimeSwitchKey::AgentFileReadTimings, Scope, SnapshotCell,
        SnapshotVersion, ValidatedSnapshot,
    };
    use std::time::{Duration, Instant};

    let membership = Arc::new(HeldMembership::default());
    let (service, access, owner) = fixture_with_authority(membership.clone()).await;
    access
        .change_share(
            &owner,
            Some("fixture-credential"),
            ShareCommand {
                selector: ResourceSelector::Sandbox {
                    sandbox_id: sandbox().id,
                },
                change: ShareChange::Create {
                    target_org_id: SubjectId("organization".into()),
                    mode: ShareMode::OrgRoles,
                },
                expected_share_revision: None,
                idempotency_key: "timing-flip".into(),
            },
        )
        .await
        .unwrap();
    let scope = Scope::AgentManager;
    let cell = Arc::new(SnapshotCell::platform(scope));
    let epoch = uuid::Uuid::new_v4();
    let install = |revision, enabled| {
        let mut values = RegistryV1::defaults(scope);
        values.insert(AgentFileReadTimings, enabled);
        cell.install(
            ValidatedSnapshot::from_effective(
                SnapshotVersion::v1(epoch, Revision::new(revision).unwrap()),
                scope,
                values,
            )
            .unwrap(),
            Instant::now(),
            Duration::ZERO,
        )
        .unwrap();
    };
    let service = service.with_runtime_policy(cell.clone());
    let output = Output::default();
    let _logs = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(output.clone())
            .finish(),
    );
    let reader = context("reader");
    let id = agent().id;
    let invalid = AgentId("absent-file-agent".into());
    install(1, false);
    for (enabled, next) in [
        (false, Some((2, true))),
        (true, Some((3, false))),
        (false, None),
    ] {
        output.0.lock().unwrap().clear();
        let read = service.read(
            &reader.caller,
            Some(&reader),
            Some("fixture-credential"),
            &id,
            "fixture.txt",
            1024,
        );
        tokio::pin!(read);
        tokio::select! {
            result = &mut read => panic!("read did not wait for membership: {result:?}"),
            () = membership.entered.notified() => {}
        }
        if let Some((revision, next_enabled)) = next {
            install(revision, next_enabled);
        }
        membership.resume.notify_one();
        let receipt = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                tokio::select! {
                    result = &mut read => break result.unwrap(),
                    () = membership.entered.notified() => membership.resume.notify_one(),
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(receipt.content_base64, "ZmlsZQ==");
        assert_eq!(receipt.size_bytes, 4);
        let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        assert_eq!(logs.contains("phase=\"auth\""), enabled, "{logs}");
        assert_eq!(logs.contains("phase=\"final_fence\""), enabled, "{logs}");
        assert!(!logs.contains("fixture.txt"));
        let refused = service
            .read(
                &reader.caller,
                Some(&reader),
                None,
                &invalid,
                "fixture.txt",
                1024,
            )
            .await;
        assert!(
            matches!(
                refused,
                Err(AgentFileError::Access(ResourceAccessError::Store(
                    ResourceAccessStoreError::NotFound
                )))
            ),
            "{refused:?}"
        );
    }
}
