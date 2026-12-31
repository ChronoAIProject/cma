use super::*;
use crate::diagnostic_context::DiagnosticContext;
use layer3_adapter::file_read_diagnostics::{self, measure, Stage};
use std::{future::Future, pin::Pin};

impl AgentFileService {
    pub fn with_read_timings(self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            access: self.access.clone(),
            adapter: self.adapter.clone(),
            runtime_hydrator: self.runtime_hydrator.clone(),
            runtime_credit: self.runtime_credit.clone(),
            task_experience: self.task_experience.clone(),
            read_timings: enabled,
            runtime_policy: self.runtime_policy.clone(),
            rename_enabled: self.rename_enabled,
            computer_recovery: self.computer_recovery,
            recovery_desktop_admitted: self.recovery_desktop_admitted,
            environment_cache: self.environment_cache.clone(),
        })
    }

    pub fn with_runtime_policy(
        mut self: Arc<Self>,
        policy: Arc<cma_runtime_policy::SnapshotCell>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .runtime_policy = Some(policy);
        self
    }

    pub async fn read(
        &self,
        caller: &crate::Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
        path: &str,
        max_bytes: u64,
    ) -> Result<AgentFileReadReceipt, AgentFileError> {
        let operation = self.read_inner(caller, context, credential, agent_id, path, max_bytes);
        use cma_runtime_policy::{RuntimePolicyReader, RuntimeSwitchKey};
        let timings = self
            .runtime_policy
            .as_ref()
            .map_or(self.read_timings, |policy| {
                policy
                    .for_operation(std::time::Instant::now())
                    .enabled(RuntimeSwitchKey::AgentFileReadTimings)
                    == Some(true)
            });
        if !timings {
            return operation.await;
        }
        let diagnostic = DiagnosticContext::current();
        file_read_diagnostics::scope(
            move |stage, outcome, elapsed_us| {
                // JSON formatters include the current scope even for a
                // parentless event. Isolate it at the same level and target so
                // restrictive filters cannot leave a private parent attached.
                let span = tracing::info_span!(target: "agent_file_read_phase", parent: None, "agent_file_read");
                if span.is_disabled() {
                    return;
                }
                let _entered = span.enter();
                tracing::info!(target: "agent_file_read_phase", parent: &span,
                phase = stage.label(), outcome = outcome.label(), elapsed_us,
                route = diagnostic.route.as_ref(), request_hash = %diagnostic.request_hash,
                "agent file read phase");
            },
            operation,
        )
        .await
    }

    fn read_inner<'a>(
        &'a self,
        caller: &'a crate::Caller,
        context: Option<&'a CallerContext>,
        credential: Option<&'a str>,
        agent_id: &'a AgentId,
        path: &'a str,
        max_bytes: u64,
    ) -> Pin<Box<impl Future<Output = Result<AgentFileReadReceipt, AgentFileError>> + 'a>> {
        // Keep the read future out of the timed and untimed dispatcher frames.
        Box::pin(async move {
            let authorized = measure(
                Stage::Authorization,
                self.authorize(
                    caller,
                    context,
                    credential,
                    agent_id,
                    ResourceCapability::ViewFiles,
                    AccessPurpose::Read,
                ),
            )
            .await?;
            let request = runtime_request(
                &authorized.snapshot.lineage.sandbox,
                agent_id,
                path,
                false,
                |sandbox, boot_id| {
                    Ok(AgentFileReadRequest {
                        owner_access: authorized
                            .decision
                            .allows(ResourceCapability::ManageSharing),
                        protected_paths: Vec::new(),
                        sandbox_id: sandbox.id.to_string(),
                        runtime_generation: generation(sandbox)?,
                        boot_id,
                        home_identity: None,
                        path: path.into(),
                        max_bytes,
                    })
                },
            )?;
            self.hydrate_runtime(&authorized.snapshot.lineage.sandbox)
                .await?;
            let response = self
                .adapter
                .read_agent_file(
                    &RuntimeHandle(runtime(&authorized.snapshot.lineage.sandbox)?),
                    &request,
                )
                .await?;
            measure(
                Stage::FinalFence,
                self.finish(&authorized, agent_id, ResourceCapability::ViewFiles),
            )
            .await?;
            Ok(response)
        })
    }
}
