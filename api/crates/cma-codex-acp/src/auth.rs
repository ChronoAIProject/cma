use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use cma_codex_acp::{
    account_publication, account_read_plan, cached_account_update, credential_mode,
    credential_reply, credential_request, keep_passed_token_field, login_declined, login_delivery,
    login_destination, login_elicitation, login_kind, login_method, login_outcome,
    login_provider_call, login_readback, login_token_type, refresh_provider_tokens,
    retained_account, select_login_field, should_fetch_account, AccountPublication,
    AccountReadMode, AuthValue, CachedAccount, CredentialMode, CredentialReply, LoginDelivery,
    LoginDestination, LoginElicitation, LoginKind, LoginProviderCall, LoginReadback,
    LoginTokenType, ProviderTokens,
};
use serde_json::{json, Map, Value};
use tokio::sync::{oneshot, Mutex};

use crate::codex_proc::CodexProc;
use crate::jsonrpc::{RpcError, RpcPeer};

pub struct AuthState {
    warm: AtomicBool,
    fetched: AtomicBool,
    account: Mutex<Option<Value>>,
    pending_logins: Mutex<HashMap<String, oneshot::Sender<Result<(), String>>>>,
    any_login: Mutex<Option<oneshot::Sender<Result<(), String>>>>,
}

impl AuthState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            warm: AtomicBool::new(false),
            fetched: AtomicBool::new(false),
            account: Mutex::new(None),
            pending_logins: Mutex::new(HashMap::new()),
            any_login: Mutex::new(None),
        })
    }

    pub fn is_warm(&self) -> bool {
        self.warm.load(Ordering::SeqCst)
    }

    pub async fn account_type(&self) -> Option<String> {
        self.account
            .lock()
            .await
            .as_ref()
            .and_then(|a| a.get("type"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    // formal: core — Read the fetched flag and refresh the account only on the first observation. | auth_rules::should_fetch_account
    pub async fn ensure_account_type(&self, codex: &CodexProc) -> Option<String> {
        if should_fetch_account(self.fetched.load(Ordering::SeqCst)) {
            let _ = self.refresh_cached_account(codex).await;
        }
        self.account_type().await
    }

    pub async fn set_account(&self, account: Option<Value>) {
        *self.account.lock().await = account;
        self.fetched.store(true, Ordering::SeqCst);
    }

    // formal: core — Remove the exact keyed recipient before applying the checked fallback route. | auth_delivery::login_delivery
    pub async fn on_login_completed(&self, params: &Value) {
        let outcome = login_outcome(
            params.get("success").and_then(Value::as_bool),
            params.get("error").and_then(Value::as_str),
        )
        .map_err(str::to_owned);
        if let LoginDestination::Keyed(id) =
            login_destination(params.get("loginId").and_then(Value::as_str))
        {
            let mut pending = self.pending_logins.lock().await;
            if let LoginDelivery::Send(tx) = login_delivery(pending.remove(id)) {
                let _ = tx.send(outcome);
                return;
            }
        }
        if let Some(tx) = self.any_login.lock().await.take() {
            let _ = tx.send(outcome);
        }
    }

    pub async fn cma_authenticate(
        &self,
        client: &RpcPeer,
        codex: &CodexProc,
    ) -> Result<Value, RpcError> {
        let (mode, result) = retrieve_credentials(client, false, None).await?;
        let tokens =
            match login_provider_call(mode, result.get("tokens").and_then(Value::as_object)) {
                LoginProviderCall::RememberWarm => {
                    self.warm.store(true, Ordering::SeqCst);
                    return Ok(json!({}));
                }
                LoginProviderCall::StartWithTokens(tokens) => tokens,
                LoginProviderCall::AuthRequired => return Err(RpcError::auth_required()),
            };
        let mut login_params = Map::new();
        let kind = match login_token_type(tokens.get("type")) {
            LoginTokenType::Default(kind) => Value::String(kind.to_owned()),
            LoginTokenType::Forward(value) => value.clone(),
        };
        login_params.insert("type".into(), kind);
        for (key, value) in tokens {
            if keep_passed_token_field(key) {
                login_params.insert(key.clone(), value.clone());
            }
        }
        codex
            .send_request("account/login/start", Value::Object(login_params))
            .await?;
        self.warm.store(false, Ordering::SeqCst);
        let _ = self.refresh_cached_account(codex).await;
        Ok(json!({}))
    }

    // formal: core — Obtain the qualified credentials and return their original token payload. | auth_delivery::refresh_provider_tokens
    pub async fn handle_token_refresh(
        &self,
        client: &RpcPeer,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let previous_account_id = params.get("previousAccountId").and_then(Value::as_str);
        let (_mode, result) = retrieve_credentials(client, true, previous_account_id).await?;
        match refresh_provider_tokens(result.get("tokens")) {
            ProviderTokens::Use(tokens) => Ok(tokens.clone()),
            ProviderTokens::Refuse => Err(RpcError::auth_required()),
        }
    }

    pub async fn authenticate(
        &self,
        client: &RpcPeer,
        codex: &CodexProc,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let method_id = params.get("methodId").and_then(Value::as_str);
        let login_type = match login_kind(login_method(method_id.map(str::as_bytes))) {
            LoginKind::Request(kind) => kind,
            LoginKind::MissingMethod => {
                return Err(RpcError::invalid_params("authenticate requires methodId"))
            }
            LoginKind::UnsupportedMethod => {
                let method_id = method_id.unwrap_or_default();
                return Err(RpcError::invalid_params(format!(
                    "Unsupported auth method: {method_id}"
                )));
            }
        };

        let (tx, rx) = oneshot::channel();
        let start = codex
            .send_request("account/login/start", json!({ "type": login_type }))
            .await?;

        match login_destination(start.get("loginId").and_then(Value::as_str)) {
            LoginDestination::Keyed(id) => {
                self.pending_logins.lock().await.insert(id.to_owned(), tx);
            }
            LoginDestination::Fallback => *self.any_login.lock().await = Some(tx),
        }

        let url = select_login_field(
            start.get("authUrl"),
            start.get("verificationUrl"),
            start.get("url"),
        )
        .and_then(Value::as_str);
        let user_code = select_login_field(start.get("userCode"), start.get("code"), None)
            .and_then(Value::as_str);
        let prompt = login_elicitation(url, user_code);
        if let Some((url, code)) = match prompt {
            LoginElicitation::Url { url } => Some((url, None)),
            LoginElicitation::UrlAndCode { url, code } => Some((url, Some(code))),
            LoginElicitation::NoUrl => None,
        } {
            let mut elicitation = Map::new();
            elicitation.insert("mode".into(), Value::String("url".into()));
            elicitation.insert("url".into(), Value::String(url.to_owned()));
            if let Some(code) = code {
                elicitation.insert("userCode".into(), Value::String(code.to_owned()));
                elicitation.insert(
                    "message".into(),
                    Value::String(format!("Sign in at {url} using code {code}")),
                );
            } else {
                elicitation.insert("message".into(), Value::String(format!("Sign in at {url}")));
            }
            let reply = client
                .send_request("elicitation/create", Value::Object(elicitation))
                .await?;
            if login_declined(reply.get("action").and_then(Value::as_str)) {
                return Err(RpcError::auth_required());
            }
        }

        match login_readback(rx.await.ok()) {
            LoginReadback::RefreshAccount { warm } => {
                self.warm.store(warm, Ordering::SeqCst);
                let _ = self.refresh_cached_account(codex).await;
                Ok(json!({}))
            }
            LoginReadback::Refused(error) => Err(RpcError::internal_error(error)),
            LoginReadback::Interrupted => {
                Err(RpcError::internal_error("Authentication did not complete"))
            }
        }
    }

    pub async fn authentication_status(&self, codex: &CodexProc) -> Result<Value, RpcError> {
        let read = account_read_plan(AccountReadMode::Status);
        let response = codex
            .send_request(
                "account/read",
                json!({ "refreshToken": read.refresh_token }),
            )
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) if read.forward_error => return Err(error),
            Err(_) => Value::Null,
        };
        let account = retained_account(project_account(response.get("account"))).cloned();
        self.set_account(account.clone()).await;
        let kind = account
            .as_ref()
            .and_then(|acc| acc.get("type"))
            .and_then(Value::as_str);
        Ok(
            match account_publication(
                kind,
                account.as_ref().and_then(|value| value.get("email")),
                account.as_ref().and_then(|value| value.get("planType")),
            ) {
                AccountPublication::ChatGpt { email, plan } => {
                    let mut out = Map::new();
                    out.insert("type".into(), Value::String("chat-gpt".into()));
                    if let Some(email) = email {
                        out.insert("email".into(), email.clone());
                    }
                    if let Some(plan) = plan {
                        out.insert("planType".into(), plan.clone());
                    }
                    Value::Object(out)
                }
                AccountPublication::ApiKey => json!({ "type": "api-key" }),
                AccountPublication::Unauthenticated => json!({ "type": "unauthenticated" }),
            },
        )
    }

    // formal: core — Retain the cached account on read failure and apply the original account on success. | auth_delivery::cached_account_update
    pub async fn refresh_cached_account(&self, codex: &CodexProc) -> Option<Value> {
        let read = account_read_plan(AccountReadMode::Refresh);
        let response = codex
            .send_request(
                "account/read",
                json!({ "refreshToken": read.refresh_token }),
            )
            .await
            .ok();
        match cached_account_update(
            response
                .as_ref()
                .map(|value| project_account(value.get("account"))),
        ) {
            CachedAccount::Keep => None,
            CachedAccount::Replace(account) => {
                let account = account.cloned();
                self.set_account(account.clone()).await;
                account
            }
        }
    }
}

// formal: no decision — Preserve the driver's missing, null or present account tag.
fn project_account(value: Option<&Value>) -> AuthValue<&Value> {
    match value {
        None => AuthValue::Missing,
        Some(Value::Null) => AuthValue::Null,
        Some(value) => AuthValue::Present(value),
    }
}

pub fn auth_methods() -> Value {
    json!([
        {
            "id": "chatgpt-device-code",
            "name": "Sign in with ChatGPT",
            "description": "Sign in with your ChatGPT account using a device code"
        }
    ])
}

// formal: core — Decode the provider reply and apply the exact credential mode and account rules. | auth_rules::credential_mode
async fn retrieve_credentials(
    client: &RpcPeer,
    force_refresh: bool,
    previous_account_id: Option<&str>,
) -> Result<(CredentialMode, Value), RpcError> {
    let request = credential_request(force_refresh, previous_account_id);
    let result = client
        .send_request(
            "cma/codex/credentials",
            json!({
                "forceRefresh": request.force_refresh,
                "previousAccountId": request.previous_account
            }),
        )
        .await
        .map_err(|_| RpcError::auth_required())?;

    let mode = credential_mode(
        result.get("mode").and_then(Value::as_str),
        force_refresh,
        previous_account_id,
        result
            .pointer("/tokens/accessToken")
            .and_then(Value::as_str),
        result
            .pointer("/tokens/chatgptAccountId")
            .and_then(Value::as_str),
    );
    match credential_reply(mode, result) {
        CredentialReply::Accepted { mode, reply } => Ok((mode, reply)),
        CredentialReply::Refused => Err(RpcError::auth_required()),
    }
}
