use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use cma_codex_acp::{
    account_status, credential_mode, login_declined, login_method, login_outcome,
    select_login_field, should_fetch_account, AccountStatus, CredentialMode, LoginMethod,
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

    pub async fn on_login_completed(&self, params: &Value) {
        let outcome = login_outcome(
            params.get("success").and_then(Value::as_bool),
            params.get("error").and_then(Value::as_str),
        )
        .map_err(str::to_owned);
        if let Some(login_id) = params.get("loginId").and_then(Value::as_str) {
            if let Some(tx) = self.pending_logins.lock().await.remove(login_id) {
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
        if mode == CredentialMode::Warm {
            self.warm.store(true, Ordering::SeqCst);
            return Ok(json!({}));
        }
        let tokens = result
            .get("tokens")
            .and_then(Value::as_object)
            .ok_or_else(RpcError::auth_required)?;
        let mut login_params = Map::new();
        login_params.insert("type".into(), Value::String("chatgptAuthTokens".into()));
        for (k, v) in tokens {
            login_params.insert(k.clone(), v.clone());
        }
        codex
            .send_request("account/login/start", Value::Object(login_params))
            .await?;
        self.warm.store(false, Ordering::SeqCst);
        let _ = self.refresh_cached_account(codex).await;
        Ok(json!({}))
    }

    pub async fn handle_token_refresh(
        &self,
        client: &RpcPeer,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let previous_account_id = params.get("previousAccountId").and_then(Value::as_str);
        let (_mode, result) = retrieve_credentials(client, true, previous_account_id).await?;
        result
            .get("tokens")
            .cloned()
            .ok_or_else(RpcError::auth_required)
    }

    pub async fn authenticate(
        &self,
        client: &RpcPeer,
        codex: &CodexProc,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let method_id = params.get("methodId").and_then(Value::as_str);
        let login_type = match login_method(method_id.map(str::as_bytes)) {
            LoginMethod::DeviceCode => "chatgptDeviceCode",
            LoginMethod::ChatGpt => "chatgpt",
            LoginMethod::Missing => {
                return Err(RpcError::invalid_params("authenticate requires methodId"))
            }
            LoginMethod::Unsupported => {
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

        if let Some(login_id) = start.get("loginId").and_then(Value::as_str) {
            self.pending_logins
                .lock()
                .await
                .insert(login_id.to_owned(), tx);
        } else {
            *self.any_login.lock().await = Some(tx);
        }

        let url = select_login_field(
            start.get("authUrl"),
            start.get("verificationUrl"),
            start.get("url"),
        )
        .and_then(Value::as_str);
        if let Some(url) = url {
            let user_code = select_login_field(start.get("userCode"), start.get("code"), None)
                .and_then(Value::as_str);
            let mut elicitation = Map::new();
            elicitation.insert("mode".into(), Value::String("url".into()));
            elicitation.insert("url".into(), Value::String(url.to_owned()));
            if let Some(code) = user_code {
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

        let completed = rx
            .await
            .map_err(|_| RpcError::internal_error("Authentication did not complete"))?;
        match completed {
            Ok(()) => {
                self.warm.store(false, Ordering::SeqCst);
                let _ = self.refresh_cached_account(codex).await;
                Ok(json!({}))
            }
            Err(err) => Err(RpcError::internal_error(err)),
        }
    }

    pub async fn authentication_status(&self, codex: &CodexProc) -> Result<Value, RpcError> {
        let resp = codex
            .send_request("account/read", json!({ "refreshToken": false }))
            .await?;
        let account = resp.get("account").filter(|v| !v.is_null()).cloned();
        self.set_account(account.clone()).await;
        let kind = account
            .as_ref()
            .and_then(|acc| acc.get("type"))
            .and_then(Value::as_str);
        Ok(match account_status(kind) {
            AccountStatus::ChatGpt => {
                let mut out = Map::new();
                out.insert("type".into(), Value::String("chat-gpt".into()));
                if let Some(email) = account.as_ref().and_then(|acc| acc.get("email")) {
                    out.insert("email".into(), email.clone());
                }
                if let Some(plan) = account.as_ref().and_then(|acc| acc.get("planType")) {
                    out.insert("planType".into(), plan.clone());
                }
                Value::Object(out)
            }
            AccountStatus::ApiKey => json!({ "type": "api-key" }),
            AccountStatus::Unauthenticated => json!({ "type": "unauthenticated" }),
        })
    }

    pub async fn refresh_cached_account(&self, codex: &CodexProc) -> Option<Value> {
        let resp = codex
            .send_request("account/read", json!({ "refreshToken": false }))
            .await
            .ok()?;
        let account = resp.get("account").filter(|v| !v.is_null()).cloned();
        self.set_account(account.clone()).await;
        account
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
    let result = client
        .send_request(
            "cma/codex/credentials",
            json!({
                "forceRefresh": force_refresh,
                "previousAccountId": previous_account_id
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
    match mode {
        CredentialMode::Warm | CredentialMode::Subscription => Ok((mode, result)),
        CredentialMode::Refuse => Err(RpcError::auth_required()),
    }
}
