//! End an application-created key after the owner path has run out of authority.
use super::{valid_provider_key_id, KeyIssuer};
use crate::SecretValue;

impl KeyIssuer {
    // formal: no decision — Bind client authentication to this issuer.
    pub fn with_client_retirement(mut self, client: &str, secret: &str) -> Self {
        self.retirement_client = Some((client.to_owned(), SecretValue::new(secret.to_owned())));
        self
    }

    // formal: no decision — Report the presence of the application's client authentication.
    pub fn has_retirement_client(&self) -> bool {
        self.retirement_client.is_some()
    }

    /// Only a positive answer for the named key settles the retirement.
    // formal: core — Only a provider key can be a path segment in the client's key namespace. | rules::valid_provider_key_id
    pub async fn end_client_key(&self, id: &str) -> bool {
        let Some((client, secret)) = &self.retirement_client else {
            return false;
        };
        if client.is_empty()
            || secret.expose().is_empty()
            || !valid_provider_key_id(id)
            || matches!(id, "." | "..")
            || id.starts_with("provided-")
        {
            return false;
        }
        self.http
            .delete(format!("{}/oauth/client-keys/{id}", self.base_url))
            .basic_auth(client, Some(secret.expose()))
            .send()
            .await
            .is_ok_and(|response| response.status() == reqwest::StatusCode::OK)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::Request,
        http::{header, StatusCode},
        Router,
    };
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn exact_application_key_accepts_only_200_for_live_and_already_ended_keys() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let statuses = [200, 200, 204, 307, 400, 401, 403, 404, 409, 429, 503];
        let app = Router::new().fallback({
            let calls = calls.clone();
            move |req: Request| async move {
                assert_eq!(req.method(), "DELETE");
                assert_eq!(
                    req.headers()[header::AUTHORIZATION],
                    "Basic Y2xpZW50OmZpeHR1cmU="
                );
                let mut seen = calls.lock().unwrap();
                let status = statuses[seen.len()];
                seen.push(req.uri().to_string());
                (
                    StatusCode::from_u16(status).unwrap(),
                    [(header::LOCATION, "/other")],
                )
            }
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let issuer = KeyIssuer::new(http, base, "fixture");
        assert!(!issuer.end_client_key("app-key").await);
        let issuer = issuer.with_client_retirement("client", "fixture");
        for invalid in ["", ".", "..", "provided-key", "x/y", "x?y", "x%2fy"] {
            assert!(!issuer.end_client_key(invalid).await);
        }
        for status in statuses {
            assert_eq!(issuer.end_client_key("app-key").await, status == 200);
        }
        assert_eq!(
            *calls.lock().unwrap(),
            vec!["/oauth/client-keys/app-key"; statuses.len()]
        );
        server.abort();
    }
}
