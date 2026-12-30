//! A private Unix socket for one pinned qualification plan per process.

use super::{CaptureBinding, Digest, Registry, RevokeCase, SelectedObservation};
mod session;
use crate::protocol::{self, Action, Mode, Request, Selection, MAX_FRAME};
use layer2_core::{
    agent_ownership::{OwnershipCoordinator, OwnershipStore},
    qualification::{
        ControlContext, ControlOperation, QualificationCheckpoint, QualificationScope,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    task::JoinHandle,
    time::timeout,
};

const IO_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanDocument {
    version: u16,
    build: String,
    request_digest: [u8; 32],
    agent_digest: [u8; 32],
    lifetime_ms: u64,
    #[serde(default)]
    mode: Mode,
    invalid_agent_digest: Option<[u8; 32]>,
    observation: Option<Selection>,
    owner_digest: Option<[u8; 32]>,
}

#[derive(Clone)]
pub struct Plan {
    digest: [u8; 32],
    context: ControlContext,
    lifetime: Duration,
    mode: Mode,
    capture: Option<CaptureBinding>,
    used: Arc<AtomicBool>,
    invalid_agent_digest: Option<[u8; 32]>,
    revoke_used: Arc<[AtomicBool; 2]>,
}

impl Plan {
    pub fn open(path: &Path, build: &str) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file()
            || !protocol::private_file(effective_owner(), metadata.uid(), metadata.mode())
        {
            return Err(refusal("qualification plan permissions refused"));
        }
        let mut bytes = Vec::new();
        file.take((MAX_FRAME + 1) as u64).read_to_end(&mut bytes)?;
        Self::parse(&bytes, build)
    }

    fn parse(bytes: &[u8], build: &str) -> io::Result<Self> {
        if !protocol::frame_fits(bytes.len()) {
            return Err(refusal("qualification plan exceeds its bound"));
        }
        let plan: PlanDocument = serde_json::from_slice(bytes)
            .map_err(|_| refusal("qualification plan schema refused"))?;
        if !crate::scalars::plan_build(plan.version, plan.build.as_bytes(), build.as_bytes()) {
            return Err(refusal("qualification plan build identity refused"));
        }
        let lifetime = Duration::from_millis(plan.lifetime_ms);
        if !super::admission::valid_lifetime(lifetime.as_nanos()) {
            return Err(refusal("qualification plan lifetime refused"));
        }
        if !protocol::revoke_selectors(plan.mode, plan.agent_digest, plan.invalid_agent_digest) {
            return Err(refusal("qualification revoke Agent selectors refused"));
        }
        let digest = Sha256::digest(bytes).into();
        let context = ControlContext::from_digests(plan.request_digest, plan.agent_digest);
        let checkpoint = protocol::selection(plan.mode, plan.observation, plan.owner_digest)
            .map_err(|_| refusal("qualification observation selector refused"))?
            .map(|selection| match selection {
                Selection::Stop => QualificationCheckpoint::Control(ControlOperation::Stop),
                Selection::Delete => QualificationCheckpoint::Control(ControlOperation::Delete),
                Selection::Renewal => QualificationCheckpoint::Renewal {
                    owner_digest: plan.owner_digest.expect("verified renewal selector"),
                },
                Selection::Handoff => QualificationCheckpoint::Handoff {
                    owner_digest: plan.owner_digest.expect("verified handoff selector"),
                },
            });
        let capture = checkpoint.map(|checkpoint| CaptureBinding {
            scope: QualificationScope::new(&plan.build, build, context, checkpoint)
                .expect("verified plan build"),
            plan_digest: Digest(digest),
            checkpoint,
            owner_digest: plan.owner_digest,
        });
        Ok(Self {
            digest,
            context,
            lifetime,
            mode: plan.mode,
            capture,
            used: Arc::new(AtomicBool::new(false)),
            invalid_agent_digest: plan.invalid_agent_digest,
            revoke_used: Arc::default(),
        })
    }
    pub fn needs_renewal_store(&self) -> bool {
        protocol::needs_store(self.mode)
    }

    fn revoke_agent(&self, case: RevokeCase) -> Option<[u8; 32]> {
        match case {
            RevokeCase::Stale => Some(self.context.agent_digest()),
            RevokeCase::Invalid => self.invalid_agent_digest,
        }
    }
}

pub struct ControlServer {
    _socket: SocketPath,
    task: JoinHandle<()>,
}

impl ControlServer {
    pub async fn stop(mut self) -> Result<(), tokio::task::JoinError> {
        self.task.abort();
        match (&mut self.task).await {
            Err(error) if error.is_cancelled() => Ok(()),
            result => result,
        }
    }

    pub fn bind(
        path: PathBuf,
        plan: Plan,
        registry: Registry,
        coordinator: Option<Arc<OwnershipCoordinator>>,
        isolated_renewal_store: Option<Arc<dyn OwnershipStore>>,
    ) -> io::Result<Self> {
        validate_parent(&path)?;
        match protocol::binding(
            plan.mode,
            coordinator.is_some(),
            isolated_renewal_store.is_some(),
        ) {
            protocol::Binding::Allowed => {}
            protocol::Binding::MissingCoordinator => {
                return Err(refusal("qualification owner selector has no coordinator"));
            }
            protocol::Binding::WrongStore => {
                return Err(refusal("qualification isolated renewal store refused"));
            }
        }
        let listener = UnixListener::bind(&path)?;
        let socket = SocketPath::own(path)?;
        fs::set_permissions(&socket.path, fs::Permissions::from_mode(0o600))?;
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if stream
                    .peer_cred()
                    .is_ok_and(|peer| peer.uid() == effective_owner())
                {
                    let _ = session::serve(
                        stream,
                        &plan,
                        &registry,
                        coordinator.as_deref(),
                        isolated_renewal_store.as_ref(),
                    )
                    .await;
                }
            }
        });
        Ok(Self {
            _socket: socket,
            task,
        })
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct SocketPath {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl SocketPath {
    fn own(path: PathBuf) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.file_type().is_socket() || metadata.uid() != effective_owner() {
            return Err(refusal("qualification socket ownership refused"));
        }
        Ok(Self {
            path,
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }

    fn remove(&self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|metadata| {
            metadata.file_type().is_socket()
                && (metadata.dev(), metadata.ino()) == (self.device, self.inode)
        }) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Drop for SocketPath {
    fn drop(&mut self) {
        self.remove();
    }
}

pub fn validate_parent(socket: &Path) -> io::Result<()> {
    if !socket.is_absolute()
        || socket
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
    {
        return Err(refusal("qualification socket path refused"));
    }
    let parent = socket
        .parent()
        .ok_or_else(|| refusal("qualification socket parent missing"))?;
    let metadata = parent.symlink_metadata()?;
    if !metadata.is_dir()
        || !protocol::private_file(effective_owner(), metadata.uid(), metadata.mode())
    {
        return Err(refusal(
            "qualification socket directory permissions refused",
        ));
    }
    Ok(())
}

fn effective_owner() -> u32 {
    // geteuid has no arguments and does not access filesystem data.
    unsafe { libc::geteuid() }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Reply {
    Armed,
    Reached {
        agent_revision: u64,
        scheduled: bool,
    },
    Cancelled,
    Released,
    Renewal {
        started: bool,
        result: Option<super::RenewalOutcome>,
        caller_dropped: bool,
    },
    ReceiverRevoke {
        attempts: u8,
    },
    ConfirmedReceiver {
        receiver_digest: [u8; 32],
    },
    Observation {
        observation: Box<SelectedObservation>,
    },
    ObservationUnavailable,
    Refused,
}

async fn read_request(stream: &mut UnixStream) -> io::Result<Request> {
    let length = stream.read_u32().await? as usize;
    if !protocol::request_fits(length) {
        return Err(refusal("qualification frame size refused"));
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(|_| refusal("qualification command schema refused"))
}

async fn write_reply(stream: &mut UnixStream, reply: &Reply) -> io::Result<()> {
    let bytes = serde_json::to_vec(reply).map_err(io::Error::other)?;
    if !protocol::frame_fits(bytes.len()) {
        return Err(refusal("qualification reply exceeds its bound"));
    }
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await
}

fn refusal(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests;
