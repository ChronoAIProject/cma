use std::sync::Arc;

use layer3_adapter::{wire::v4::CredentialPlan, GithubCredentialRoute};
use tokio::sync::RwLock;

use crate::failure::{Result, RuntimeError};

const MAX_CREDENTIAL_BYTES: usize = 64 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Credential {
    pub(super) value: String,
    pub(super) generation: Option<u64>,
    pub(super) github_route: Option<GithubCredentialRoute>,
    pub(super) github_public_only: bool,
}

#[derive(Clone, Default)]
pub(crate) struct CredentialHolder {
    inner: Arc<RwLock<Option<Credential>>>,
    pub(crate) tool_proxy_serving: Arc<std::sync::atomic::AtomicBool>,
}

impl CredentialHolder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) async fn install(&self, credential: &CredentialPlan) -> Result<()> {
        let value = credential.value.expose();
        if value.is_empty()
            || value.len() > MAX_CREDENTIAL_BYTES
            || value.contains('\r')
            || value.contains('\n')
        {
            return Err(RuntimeError::rejected(
                "credential_invalid",
                "runtime credential is empty or not a usable bearer value",
            ));
        }
        if credential.custody_generation == Some(0) {
            return Err(RuntimeError::rejected(
                "credential_generation_invalid",
                "credential custody generation must be positive",
            ));
        }
        if credential
            .github_route
            .as_ref()
            .is_some_and(|route| credential.custody_generation.is_none() || !route.is_valid())
        {
            return Err(RuntimeError::rejected(
                "credential_github_route_invalid",
                "GitHub route requires a valid selector and credential generation",
            ));
        }
        if credential.github_public_only
            && (credential.custody_generation.is_none() || credential.github_route.is_some())
        {
            return Err(RuntimeError::rejected(
                "credential_public_github_invalid",
                "anonymous GitHub reads require generated unselected authority",
            ));
        }
        let candidate = Credential {
            value: value.to_string(),
            generation: credential.custody_generation,
            github_route: credential.github_route.clone(),
            github_public_only: credential.github_public_only,
        };
        let mut current = self.inner.write().await;
        if let Some(installed) = current.as_ref() {
            match (installed.generation, candidate.generation) {
                (Some(old), Some(new)) if new < old => {
                    return Err(RuntimeError::rejected(
                        "credential_generation_rollback",
                        "credential custody generation moved backwards",
                    ));
                }
                (Some(old), Some(new)) if new == old && installed != &candidate => {
                    return Err(RuntimeError::rejected(
                        "credential_generation_conflict",
                        "credential custody generation was reused with another value or route",
                    ));
                }
                (Some(_), None) => {
                    return Err(RuntimeError::rejected(
                        "credential_generation_rollback",
                        "a generated credential cannot be replaced without its generation",
                    ));
                }
                _ => {}
            }
        }
        let replaced = current.is_some();
        *current = Some(candidate);
        tracing::info!(replaced, "runtime credential installed");
        Ok(())
    }

    pub(super) async fn get(&self) -> Option<Credential> {
        self.inner.read().await.clone()
    }

    pub(super) async fn is_current(&self, credential: &Credential) -> bool {
        self.inner.read().await.as_ref() == Some(credential)
    }

    pub(crate) async fn has_github_repository_scope(&self) -> bool {
        self.inner.read().await.as_ref().is_some_and(|credential| {
            credential
                .github_route
                .as_ref()
                .is_some_and(|route| route.repository_scope.is_some())
        })
    }

    pub(crate) async fn tool_proxy_generation(&self) -> Option<u64> {
        if !self
            .tool_proxy_serving
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return None;
        }
        self.get().await.and_then(|value| value.generation)
    }

    pub(crate) async fn current(&self) -> Option<layer3_adapter::RuntimeCredential> {
        self.get()
            .await
            .map(|value| layer3_adapter::RuntimeCredential::new(value.value))
    }
}
