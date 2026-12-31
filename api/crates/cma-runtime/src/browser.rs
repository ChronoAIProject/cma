use crate::{
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
};
use cma_runtime::browser_policy::{
    browser_control_identity, browser_directory_identity, browser_mediator_code,
    browser_process_group_target, browser_reply, browser_reply_remaining, browser_search_path,
    BrowserReply,
};
use cma_runtime_wire::browser::{BrowserObservation, BrowserRequest};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

pub(crate) struct Browser {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    incoming: Vec<u8>,
    sequence: u64,
    transport_closed: bool,
    _managed: crate::writer_fence::ManagedChild,
}

// formal: core — Bind the displayed state root, boot and Agent before the SHA-256 and temporary-directory effects. | browser_policy::browser_directory_identity
pub(crate) fn directory(config: &RuntimeConfig, boot: &str, agent: &str) -> PathBuf {
    let identity = browser_directory_identity(&config.state_root.to_string_lossy(), boot, agent);
    let digest = format!("{:x}", Sha256::digest(identity));
    std::env::temp_dir().join(format!("cma-browser-{}", &digest[..24]))
}

impl Browser {
    // formal: core — Use the admitted browser directory and exact launcher PATH in the existing child setup. | browser_policy::browser_search_path
    pub(crate) async fn start(config: &RuntimeConfig, boot: &str, agent: &str) -> Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let root = directory(config, boot, agent);
        tokio::fs::create_dir_all(&root)
            .await
            .map_err(|_| unavailable())?;
        tokio::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))
            .await
            .map_err(|_| unavailable())?;
        for (name, bytes) in [
            (
                "mediator.cjs",
                include_str!("../../layer4-runtime/src/browser/mediator.cjs"),
            ),
            (
                "devtools.cjs",
                include_str!("../../layer4-runtime/src/browser/devtools.cjs"),
            ),
            (
                "control.cjs",
                include_str!("../../layer4-runtime/src/browser/control.cjs"),
            ),
            (
                "input.cjs",
                include_str!("../../layer4-runtime/src/browser/input.cjs"),
            ),
        ] {
            tokio::fs::write(root.join(name), bytes)
                .await
                .map_err(|_| unavailable())?;
        }
        let mut command = Command::new("node");
        command
            .arg(root.join("mediator.cjs"))
            .arg(&root)
            .env_clear()
            .env("HOME", &root)
            .env(
                "PATH",
                browser_search_path(config.process_env.get("PATH").map(String::as_str)),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(test)]
        if let Some(binary) = config.process_env.get("CMA_BROWSER_BINARY") {
            command.env("CMA_BROWSER_BINARY", binary);
        }
        command.process_group(0);
        let permit = crate::writer_fence::ManagedSpawnPermit::begin();
        let mut child = command.spawn().map_err(|_| unavailable())?;
        let managed = permit.register(child.id());
        let input = child.stdin.take().ok_or_else(unavailable)?;
        let output = BufReader::new(child.stdout.take().ok_or_else(unavailable)?);
        Ok(Self {
            child,
            input,
            output,
            incoming: Vec::new(),
            sequence: 0,
            transport_closed: false,
            _managed: managed,
        })
    }

    // formal: no decision — Return the recorded transport state unchanged.
    pub(crate) fn transport_closed(&self) -> bool {
        self.transport_closed
    }

    // formal: core — Apply the mediator reply decision before forwarding the unchanged wire-validated observation. | browser_policy::browser_reply
    pub(crate) async fn exchange(
        &mut self,
        request: &BrowserRequest,
    ) -> Result<BrowserObservation> {
        let value = self
            .raw(serde_json::to_value(request).map_err(|_| unavailable())?)
            .await?;
        let observation: BrowserObservation =
            serde_json::from_value(value).map_err(|_| unavailable())?;
        if !observation.valid() {
            return Err(unavailable());
        }
        Ok(observation)
    }

    // formal: core — Require a mediator context and bind the receipt identity before applying the existing wire status validator. | browser_policy::browser_control_identity
    pub(crate) async fn control(
        &mut self,
        request: &cma_runtime_wire::browser_control::BrowserControlRequest,
    ) -> Result<cma_runtime_wire::browser_control::BrowserControlReceipt> {
        let mut value = serde_json::to_value(request).map_err(|_| unavailable())?;
        value["operation"] = serde_json::json!("control");
        let value = self.raw(value).await?;
        let identity = browser_control_identity(
            request.agent_id.as_str(),
            &request.boot_id,
            value["context_id"].as_str(),
        )
        .ok_or_else(unavailable)?;
        let control: cma_runtime_wire::browser_control::BrowserControlStatus =
            serde_json::from_value(value).map_err(|_| unavailable())?;
        if !control.valid() {
            return Err(unavailable());
        }
        Ok(cma_runtime_wire::browser_control::BrowserControlReceipt {
            agent_id: cma_runtime_wire::agent::AgentSlot(identity.agent_id.to_owned()),
            boot_id: identity.boot_id.to_owned(),
            context_id: identity.context_id,
            control,
        })
    }

    // formal: core — Apply the mediator frame bound, request ordering and mapped public errors around the timed child-pipe exchange. | browser_policy::browser_reply
    async fn raw(&mut self, mut value: serde_json::Value) -> Result<serde_json::Value> {
        let operation = async {
            self.sequence += 1;
            value["id"] = serde_json::json!(self.sequence);
            let mut encoded = serde_json::to_vec(&value).map_err(|_| unavailable())?;
            encoded.push(b'\n');
            if self.input.write_all(&encoded).await.is_err() {
                self.transport_closed = true;
                return Err(unavailable());
            }
            let value = loop {
                let read = (&mut self.output)
                    .take(browser_reply_remaining(self.incoming.len() as u64))
                    .read_until(b'\n', &mut self.incoming)
                    .await;
                if read.is_err() || self.incoming.last() != Some(&b'\n') {
                    self.transport_closed = true;
                    return Err(unavailable());
                }
                let encoded = std::mem::take(&mut self.incoming);
                let value: serde_json::Value =
                    serde_json::from_slice(&encoded).map_err(|_| unavailable())?;
                let identifier = value["id"].as_u64().ok_or_else(unavailable)?;
                match browser_reply(self.sequence, identifier) {
                    BrowserReply::IgnoreOlder => continue,
                    BrowserReply::Refuse => return Err(unavailable()),
                    BrowserReply::Current => {}
                }
                if let Some(error) = value["error"].as_str() {
                    return Err(RuntimeError::rejected(
                        browser_mediator_code(error.as_bytes()),
                        "Browser control request refused",
                    ));
                }
                break value;
            };
            Ok(value["value"].clone())
        };
        tokio::time::timeout(Duration::from_secs(12), operation)
            .await
            .map_err(|_| unavailable())?
    }
}

impl Drop for Browser {
    // formal: core — Apply the verified target conversion to this child before signalling its process group. | browser_policy::browser_process_group_target
    fn drop(&mut self) {
        if let Some(target) = browser_process_group_target(self.child.id()) {
            unsafe {
                libc::kill(target, libc::SIGTERM);
            }
        }
    }
}

// formal: no decision — Report the fixed browser transport refusal.
fn unavailable() -> RuntimeError {
    RuntimeError::rejected("browser_disconnected", "Agent browser is unavailable")
}
