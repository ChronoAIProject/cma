use super::{ConfigError, Secret};
use crate::effective_config::{conditional, masked, native, registry};
use cma_effective_config::Origin;

/// Optional renewable outbound CMA authentication. The separate configured
/// service bearer continues to authenticate inbound gateway rekey requests.
#[derive(Debug, Clone)]
pub struct ServiceAccountConfig {
    pub client_id: String,
    pub client_secret: Secret,
}

pub(crate) const INVALID_CREDENTIALS: &str =
    "CMA service-account client ID and secret must both be printable, nonempty environment values";

impl ServiceAccountConfig {
    pub(super) fn from_env() -> Result<Option<Self>, ConfigError> {
        let id = native(&registry::CMAEG_CMA_CLIENT_ID);
        let secret = native(&registry::CMAEG_CMA_CLIENT_SECRET);
        let invalid = || ConfigError::InvalidManagement {
            detail: INVALID_CREDENTIALS.into(),
        };
        let (id, secret) = match (id, secret) {
            (None, None) => {
                conditional(&registry::CMAEG_CMA_CLIENT_ID);
                conditional(&registry::CMAEG_CMA_CLIENT_SECRET);
                return Ok(None);
            }
            (Some(id), Some(secret)) => (id, secret),
            _ => return Err(invalid()),
        };
        let client_id = id.into_string().map_err(|_| invalid())?;
        let client_secret = secret.into_string().map_err(|_| invalid())?;
        for value in [&client_id, &client_secret] {
            if value.is_empty()
                || value.len() > 4096
                || !value.bytes().all(|byte| (33..=126).contains(&byte))
            {
                return Err(invalid());
            }
        }
        masked(&registry::CMAEG_CMA_CLIENT_ID, Origin::Env);
        masked(&registry::CMAEG_CMA_CLIENT_SECRET, Origin::Env);
        Ok(Some(Self {
            client_id,
            client_secret: Secret::new(client_secret),
        }))
    }
}
