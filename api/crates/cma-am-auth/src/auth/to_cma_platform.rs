//! Definitions that move to `cma-platform`.

/// How CMA establishes the caller attached to an HTTP request.
#[derive(Clone)]
pub enum AuthMode {
    Provider {
        base_url: String,
        client_id: String,
        client_secret: String,
        public_url: String,
    },
    Trusted {
        subject: String,
    },
}

impl std::fmt::Debug for AuthMode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Provider {
                base_url,
                client_id,
                public_url,
                ..
            } => formatter
                .debug_struct("Provider")
                .field("base_url", base_url)
                .field("client_id", client_id)
                .field("client_secret", &"<redacted>")
                .field("public_url", public_url)
                .finish(),
            Self::Trusted { subject } => formatter
                .debug_struct("Trusted")
                .field("subject", subject)
                .finish(),
        }
    }
}
