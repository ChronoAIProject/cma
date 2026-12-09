use super::*;
use axum::{extract::FromRequestParts, http::request::Parts};

pub(crate) const PERMISSION: &str = "cma:admin:settings";
pub(crate) struct SettingsReader;

impl<S: CreatorAuthState + Send + Sync> FromRequestParts<S> for SettingsReader {
    type Rejection = CreatorAuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let token = bearer(&parts.headers).ok_or(CreatorAuthError::NotAuthenticated)?;
        if cma_service_auth::is_service_key(token) {
            return Err(CreatorAuthError::Forbidden);
        }
        let service = state
            .creator_auth()
            .service
            .as_ref()
            .ok_or(CreatorAuthError::Forbidden)?;
        let principal = service
            .authenticate(&parts.headers)
            .await
            .map_err(service_error)?;
        crate::request_audit::bind(
            &principal.subject,
            None,
            cma_service_auth::request_audit::Credential::Bearer,
        )
        .await?;
        if principal
            .permissions
            .iter()
            .any(|grant| grant == PERMISSION)
        {
            Ok(Self)
        } else {
            Err(CreatorAuthError::Forbidden)
        }
    }
}
