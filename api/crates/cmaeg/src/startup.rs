//! Diagnostics at the service entry point must survive a disabled or queued logger.
use crate::config::ConfigError;
use std::{error::Error, fmt};

type Cause = Box<dyn Error + Send + Sync>;

pub(crate) struct Refusal {
    check: &'static str,
    cause: Option<Cause>,
}

impl Refusal {
    pub(crate) fn reason(message: &'static str) -> Self {
        Self {
            check: message,
            cause: None,
        }
    }

    fn new(check: &'static str, cause: Cause) -> Self {
        // Keep the more specific inner check when composition crosses a subsystem boundary.
        match cause.downcast::<Self>() {
            Ok(inner) => *inner,
            Err(cause) => Self {
                check,
                cause: Some(cause),
            },
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.check)?;
        if let Some(config) = self
            .cause
            .as_deref()
            .and_then(|error| error.downcast_ref::<ConfigError>())
        {
            config.write_startup_settings(f)?;
        }
        Ok(())
    }
}

impl fmt::Debug for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Error for Refusal {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|error| error as &(dyn Error + 'static))
    }
}

impl From<ConfigError> for Refusal {
    fn from(error: ConfigError) -> Self {
        let check = match &error {
            ConfigError::InvalidManagement { .. } => "configure gateway management",
            ConfigError::InvalidMedia { .. } | ConfigError::MediaTransformer { .. } => {
                "configure gateway media"
            }
            ConfigError::InvalidConsole { .. } => "configure gateway Console",
            ConfigError::Routing(_) => "configure gateway routing",
            _ => "configure gateway",
        };
        Self::new(check, error.into())
    }
}

pub(crate) trait StartupCheck<T> {
    fn check(self, name: &'static str) -> Result<T, Refusal>;
}

impl<T, E: Into<Cause>> StartupCheck<T> for Result<T, E> {
    fn check(self, name: &'static str) -> Result<T, Refusal> {
        self.map_err(|cause| Refusal::new(name, cause.into()))
    }
}

impl ConfigError {
    fn write_startup_settings(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidListen { name, .. } | Self::InvalidDuration { name, .. } => {
                write!(f, " ({name})")
            }
            Self::InvalidProviders { .. } => f.write_str(" (CMAEG_PROVIDERS)"),
            Self::InvalidMaxInflight { .. } => f.write_str(" (CMAEG_PROVIDER_MAX_INFLIGHT)"),
            Self::MediaTransformer { .. } => f.write_str(" (CMAEG_MEDIA_FFMPEG_DIR)"),
            Self::InvalidManagement { detail }
            | Self::InvalidConsole { detail }
            | Self::InvalidMedia { detail }
            | Self::Routing(detail) => {
                // These legacy diagnostics can contain an input value. Only emit
                // descriptor names owned by the gateway, never the diagnostic itself.
                if detail == crate::config::service_account::INVALID_CREDENTIALS {
                    return write!(
                        f,
                        " (CMAEG_CMA_CLIENT_ID, CMAEG_CMA_CLIENT_SECRET): {}",
                        crate::config::service_account::INVALID_CREDENTIALS
                    );
                }
                if detail.starts_with("set only one of ") {
                    f.write_str(" (set only one)")?;
                }
                let words = detail.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_');
                let mut settings = Vec::new();
                for word in words.filter(|word| word.starts_with("CMAEG_")) {
                    if let Some(name) = crate::effective_config::registry::setting_name(word) {
                        if !settings.contains(&name) {
                            write!(f, " ({name})")?;
                            settings.push(name);
                            if settings.len() == 3 {
                                break;
                            }
                        }
                    }
                }
                Ok(())
            }
        }
    }
}
