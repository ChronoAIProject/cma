//! The pinned native Codex process owns device-code OAuth and token renewal.
//! No local operator login, shell invocation or sandbox assignment is involved.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};
use zeroize::Zeroizing;

use cma_auth::SecretValue;

use super::{subscription_tokens::SubscriptionTokens, SubscriptionError};

#[path = "native_codex_ingress_cache.rs"]
mod ingress_cache;

#[cfg(all(
    any(
        all(target_os = "linux", target_env = "gnu"),
        all(
            target_os = "linux",
            target_env = "musl",
            target_vendor = "unknown",
            target_pointer_width = "64",
            target_endian = "little",
        ),
        target_os = "macos",
    ),
    any(target_arch = "x86_64", target_arch = "aarch64"),
))]
#[path = "native_codex_ingress_home.rs"]
mod ingress_home;

#[path = "native_codex_ingress_protocol.rs"]
mod ingress_protocol;

#[path = "native_codex_ingress_request.rs"]
mod ingress_request;

#[path = "native_codex_ingress_response.rs"]
mod ingress_response;

const CALL_TIMEOUT: Duration = Duration::from_secs(8);
pub(super) const LOGIN_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const MAX_FRAME_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceLogin {
    pub login_id: String,
    pub verification_url: String,
    pub user_code: String,
}

pub(crate) struct NativeCodex {
    child: Option<Child>,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    home: Option<PathBuf>,
    next_id: u64,
    completed: Option<(String, bool)>,
}

impl NativeCodex {
    // formal: core — Apply the private native home plan and preserve the cleanup selected by the spawn result. | rules::native_home_plan
    pub(crate) async fn open(
        binary: &Path,
        cache: Option<&SecretValue>,
    ) -> Result<Self, SubscriptionError> {
        let home = std::env::temp_dir().join(format!("cma-codex-oauth-{}", uuid::Uuid::new_v4()));
        Self::open_with_home(binary, cache, home).await
    }

    // formal: core — Seed only the supplied cache in the private home and remove that home if the spawn fails. | rules::native_home_plan
    async fn open_with_home(
        binary: &Path,
        cache: Option<&SecretValue>,
        home: PathBuf,
    ) -> Result<Self, SubscriptionError> {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        let plan = crate::rules::native_home_plan(cache);
        std::fs::DirBuilder::new()
            .mode(plan.directory_mode)
            .create(&home)
            .map_err(|_| SubscriptionError::Unavailable)?;
        let spawn = || -> Result<Child, SubscriptionError> {
            if let Some((cache, mode)) = plan.seed {
                use std::io::Write as _;
                let mut file = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(mode)
                    .open(home.join("auth.json"))
                    .map_err(|_| SubscriptionError::Unavailable)?;
                file.write_all(cache.expose().as_bytes())
                    .map_err(|_| SubscriptionError::Unavailable)?;
            }
            Command::new(binary)
                .arg("app-server")
                .arg("-c")
                .arg("cli_auth_credentials_store=\"file\"")
                .env_clear()
                .env("PATH", "/usr/local/bin:/usr/bin:/bin")
                .env("CODEX_HOME", &home)
                .current_dir(&home)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| SubscriptionError::Unavailable)
        };
        let launch = crate::rules::native_spawn_result(spawn());
        if launch.remove_home {
            let _ = std::fs::remove_dir_all(&home);
        }
        let mut child = launch.child?;
        let input = child.stdin.take().ok_or(SubscriptionError::Unavailable)?;
        let output = BufReader::new(child.stdout.take().ok_or(SubscriptionError::Unavailable)?);
        let mut native = Self {
            child: Some(child),
            input,
            output,
            home: Some(home),
            next_id: 0,
            completed: None,
        };
        native.call("initialize", json!({
            "clientInfo": {"name": "cma_subscription_connection", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": false}
        })).await?;
        native.send(json!({"method": "initialized"})).await?;
        Ok(native)
    }

    // formal: blocked — Read the native response and project serde_json, reqwest::Url and UUID facts into device login validation. | native_device_login_keeps_its_exact_endpoint
    pub(crate) async fn login(&mut self) -> Result<DeviceLogin, SubscriptionError> {
        let response = self
            .call("account/login/start", json!({"type":"chatgptDeviceCode"}))
            .await?;
        let field = |key| {
            response
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or(SubscriptionError::InvalidAccount)
        };
        let login = DeviceLogin {
            login_id: field("loginId")?,
            verification_url: field("verificationUrl")?,
            user_code: field("userCode")?,
        };
        validate_device_login(&login)?;
        Ok(login)
    }

    // formal: core — Match the original login completion and preserve its result or the existing expiry on timeout. | rules::native_completion
    pub(crate) async fn wait_login(
        &mut self,
        login: &DeviceLogin,
    ) -> Result<SecretValue, SubscriptionError> {
        let observed = tokio::time::timeout(LOGIN_TIMEOUT, async {
            loop {
                if let Some((id, success)) = self.completed.take() {
                    use crate::rules::NativeLoginCompletion;
                    return match crate::rules::native_completion(&id, &login.login_id, success) {
                        NativeLoginCompletion::InvalidAccount => {
                            Err(SubscriptionError::InvalidAccount)
                        }
                        NativeLoginCompletion::SignInRequired => {
                            Err(SubscriptionError::SignInRequired)
                        }
                        NativeLoginCompletion::ReadCache => self.cache().await,
                    };
                }
                let frame = self.frame().await?;
                self.notification(&frame);
            }
        })
        .await;
        crate::rules::refresh_cached_value(observed.ok(), SubscriptionError::Expired)?
    }

    // formal: core — Read the cache only after the native response reports the accepted account type. | rules::native_account_type
    pub(crate) async fn refresh(&mut self) -> Result<SecretValue, SubscriptionError> {
        let result = self
            .call("account/read", json!({"refreshToken":true}))
            .await?;
        if !crate::rules::native_account_type(
            result.pointer("/account/type").and_then(Value::as_str),
        ) {
            return Err(SubscriptionError::SignInRequired);
        }
        self.cache().await
    }

    // formal: no decision — Send the original login ID and forward the native call result.
    pub(crate) async fn cancel(&mut self, id: &str) -> Result<(), SubscriptionError> {
        self.call("account/login/cancel", json!({"loginId":id}))
            .await?;
        Ok(())
    }

    // formal: core — Select the original native home or return its existing missing-home refusal. | rules::refresh_cached_value
    async fn cache(&self) -> Result<SecretValue, SubscriptionError> {
        let home = crate::rules::refresh_cached_value(
            self.home.as_ref(),
            SubscriptionError::Unavailable,
        )?;
        let path = home.join("auth.json");
        read_native_cache(&path).await
    }

    // formal: core — Use the next request ID and the verified reply selection and keep the original timeout refusal. | rules::native_reply
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, SubscriptionError> {
        let id = crate::rules::candidate_revision(
            self.next_id,
            super::subscription_store::overflow_subscription_revision,
        );
        self.next_id = id;
        let observed = tokio::time::timeout(CALL_TIMEOUT, async {
            self.send(json!({"id":id, "method":method, "params":params}))
                .await?;
            loop {
                let frame = self.frame().await?;
                use crate::rules::NativeReply;
                match crate::rules::native_reply(
                    frame.get("id").and_then(Value::as_u64),
                    id,
                    frame.get("result"),
                ) {
                    NativeReply::ReturnResult(result) => {
                        // Provider messages may contain credentials.
                        return Ok(result.clone());
                    }
                    NativeReply::MissingResult => return Err(SubscriptionError::Unavailable),
                    NativeReply::InspectNotification => self.notification(&frame),
                }
            }
        })
        .await;
        crate::rules::refresh_cached_value(observed.ok(), SubscriptionError::Unavailable)?
    }

    // formal: core — Write the serialized payload with the verified terminator and flush only after the write succeeds. | rules::terminate_frame
    async fn send(&mut self, value: Value) -> Result<(), SubscriptionError> {
        let mut bytes =
            Zeroizing::new(serde_json::to_vec(&value).map_err(|_| SubscriptionError::Unavailable)?);
        crate::rules::terminate_frame(&mut bytes);
        self.input
            .write_all(&bytes)
            .await
            .map_err(|_| SubscriptionError::Unavailable)?;
        self.input
            .flush()
            .await
            .map_err(|_| SubscriptionError::Unavailable)
    }

    // formal: core — Parse only the bounded, terminated bytes approved by the native frame rule. | rules::valid_native_frame
    async fn frame(&mut self) -> Result<Value, SubscriptionError> {
        let mut bytes = Zeroizing::new(Vec::new());
        let size = (&mut self.output)
            .take(MAX_FRAME_BYTES + 1)
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(|_| SubscriptionError::Unavailable)?;
        if !crate::rules::valid_native_frame(size as u64, MAX_FRAME_BYTES, bytes.last().copied()) {
            return Err(SubscriptionError::Unavailable);
        }
        serde_json::from_slice(&bytes).map_err(|_| SubscriptionError::Unavailable)
    }

    // formal: core — Store the exact ID and success from a recognized complete notification. | rules::native_login_notification
    fn notification(&mut self, frame: &Value) {
        if let Some((id, success)) = crate::rules::native_login_notification(
            frame.get("method").and_then(Value::as_str),
            frame.pointer("/params/loginId").and_then(Value::as_str),
            frame.pointer("/params/success").and_then(Value::as_bool),
        ) {
            self.completed = Some((id.to_owned(), success));
        }
    }
}

// formal: blocked — Reqwest URL and UUID parsing supply the actual endpoint and parse result to admit_native_device_login before returning the decoded login. | native_device_login_keeps_its_exact_endpoint
fn validate_device_login(login: &DeviceLogin) -> Result<(), SubscriptionError> {
    let url = reqwest::Url::parse(&login.verification_url)
        .map_err(|_| SubscriptionError::InvalidAccount)?;
    if !crate::rules::admit_native_device_login(
        crate::rules::NativeDeviceEndpoint {
            scheme: url.scheme(),
            host: url.host_str(),
            path: url.path(),
            username: url.username(),
            password: url.password(),
            query: url.query(),
            fragment: url.fragment(),
        },
        login.user_code.as_bytes(),
        uuid::Uuid::parse_str(&login.login_id),
    ) {
        return Err(SubscriptionError::InvalidAccount);
    }
    Ok(())
}

// formal: core — Read through the checked descriptor and retain only the bounded, validated private cache. | rules::valid_cache_file
async fn read_native_cache(path: &Path) -> Result<SecretValue, SubscriptionError> {
    use crate::rules::NATIVE_CACHE_BYTES;
    use std::os::unix::fs::MetadataExt as _;

    // A native atomic replacement must be read through the descriptor we check.
    let mut file = tokio::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .await
        .map_err(|_| SubscriptionError::InvalidAccount)?;
    let metadata = file
        .metadata()
        .await
        .map_err(|_| SubscriptionError::InvalidAccount)?;
    if !crate::rules::valid_cache_file(
        metadata.is_file(),
        metadata.len(),
        metadata.nlink(),
        metadata.mode(),
    ) {
        return Err(SubscriptionError::InvalidAccount);
    }
    let mut text = Zeroizing::new(String::new());
    (&mut file)
        .take(NATIVE_CACHE_BYTES + 1)
        .read_to_string(&mut text)
        .await
        .map_err(|_| SubscriptionError::Unavailable)?;
    let cache = SecretValue::new(std::mem::take(&mut *text));
    SubscriptionTokens::from_native_cache(&cache)?;
    Ok(cache)
}

#[cfg(test)]
#[path = "native_codex_cache_tests.rs"]
mod cache_tests;

impl Drop for NativeCodex {
    // formal: core — Stop an existing child and schedule its exact cleanup only if the runtime is available. | rules::native_cleanup
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = child.start_kill();
        let home = self.home.take();
        if let Some((runtime, home)) =
            crate::rules::native_cleanup(tokio::runtime::Handle::try_current(), home)
        {
            runtime.spawn(async move {
                let _ = child.wait().await;
                if let Some(home) = home {
                    let _ = tokio::fs::remove_dir_all(home).await;
                }
            });
        }
    }
}
