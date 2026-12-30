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
    pub(crate) async fn open(
        binary: &Path,
        cache: Option<&SecretValue>,
    ) -> Result<Self, SubscriptionError> {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        let home = std::env::temp_dir().join(format!("cma-codex-oauth-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&home)
            .map_err(|_| SubscriptionError::Unavailable)?;
        let spawn = || -> Result<Child, SubscriptionError> {
            if let Some(cache) = cache {
                use std::io::Write as _;
                let mut file = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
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
        let mut child = match spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&home);
                return Err(error);
            }
        };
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

    pub(crate) async fn wait_login(
        &mut self,
        login: &DeviceLogin,
    ) -> Result<SecretValue, SubscriptionError> {
        tokio::time::timeout(LOGIN_TIMEOUT, async {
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
        .await
        .map_err(|_| SubscriptionError::Expired)?
    }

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

    pub(crate) async fn cancel(&mut self, id: &str) -> Result<(), SubscriptionError> {
        self.call("account/login/cancel", json!({"loginId":id}))
            .await?;
        Ok(())
    }

    async fn cache(&self) -> Result<SecretValue, SubscriptionError> {
        let path = self
            .home
            .as_ref()
            .ok_or(SubscriptionError::Unavailable)?
            .join("auth.json");
        read_native_cache(&path).await
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, SubscriptionError> {
        self.next_id += 1;
        let id = self.next_id;
        tokio::time::timeout(CALL_TIMEOUT, async {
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
        .await
        .map_err(|_| SubscriptionError::Unavailable)?
    }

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
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = child.start_kill();
        let home = self.home.take();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = child.wait().await;
                if let Some(home) = home {
                    let _ = tokio::fs::remove_dir_all(home).await;
                }
            });
        }
    }
}
