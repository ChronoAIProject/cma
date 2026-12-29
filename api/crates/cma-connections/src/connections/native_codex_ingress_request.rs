//! Fixed request bytes for the future qualified native refresh worker.

use std::io::{self, Write as _};

use layer3_adapter::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy,
    IngressWorkScope, ReservationBundle, SharedOwned,
};
use serde::Serialize;
use zeroize::Zeroizing;

use super::{ingress_protocol::NativeFrameError, SecretValue};

use crate::rules::{native_request_bytes, write_native_request, NativeRequestKind};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "native refresh request qualification pending")
)]
pub(super) enum NativeRefreshRequest {
    Initialize { id: u64 },
    Initialized,
    ReadAccount { id: u64 },
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "native refresh request qualification pending")
)]
impl NativeRefreshRequest {
    pub(super) fn encode_owned(
        self,
        source: &IngressWorkScope,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        let version = env!("CARGO_PKG_VERSION");
        let capacity = self.maximum_bytes(version)?;
        RequestBuffer::admit(source, policy, capacity)?.encode(self, version)
    }

    // formal: blocked — Project the native request variant and string bytes before verified sizing. | maximum_bound_includes_exact_version_escapes_and_final_lf
    fn maximum_bytes(self, version: &str) -> Result<usize, AdmissionRefusal> {
        let kind = match self {
            Self::Initialize { .. } => NativeRequestKind::Initialize,
            Self::Initialized => NativeRequestKind::Initialized,
            Self::ReadAccount { .. } => NativeRequestKind::ReadAccount,
        };
        native_request_bytes(kind, version.as_bytes()).ok_or(AdmissionRefusal::InvalidPlan {
            phase: "native refresh request layout",
        })
    }

    fn write(self, writer: &mut BoundedWriter<'_>, version: &str) -> serde_json::Result<()> {
        #[cfg(test)]
        tests::SERIALIZER_ENTRIES.with(|entries| entries.set(entries.get() + 1));
        match self {
            Self::Initialize { id } => serde_json::to_writer(
                writer,
                &Request {
                    id,
                    method: "initialize",
                    params: Initialize {
                        client_info: ClientInfo {
                            name: "cma_subscription_connection",
                            version,
                        },
                        capabilities: Capabilities {
                            experimental_api: false,
                        },
                    },
                },
            ),
            Self::Initialized => serde_json::to_writer(
                writer,
                &Notification {
                    method: "initialized",
                },
            ),
            Self::ReadAccount { id } => serde_json::to_writer(
                writer,
                &Request {
                    id,
                    method: "account/read",
                    params: ReadAccount {
                        refresh_token: true,
                    },
                },
            ),
        }
    }
}

#[derive(Serialize)]
struct Request<P> {
    id: u64,
    method: &'static str,
    params: P,
}

#[derive(Serialize)]
struct Notification {
    method: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Initialize<'a> {
    client_info: ClientInfo<'a>,
    capabilities: Capabilities,
}

#[derive(Serialize)]
struct ClientInfo<'a> {
    name: &'static str,
    version: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    experimental_api: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadAccount {
    refresh_token: bool,
}

struct RequestBuffer {
    bytes: Zeroizing<Vec<u8>>,
    storage: ReservationBundle,
}

impl RequestBuffer {
    fn admit(
        source: &IngressWorkScope,
        policy: &IngressOwnershipPolicy,
        capacity: usize,
    ) -> Result<Self, NativeFrameError> {
        if !source.shares_custody_domain(policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "native refresh request ownership",
            }
            .into());
        }
        let storage = policy.admit(IngressClass::Data, request_plan(capacity)?)?;
        Ok(Self {
            bytes: Zeroizing::new(vec![0; capacity]),
            storage,
        })
    }

    fn encode(
        self,
        request: NativeRefreshRequest,
        version: &str,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        self.finish(|writer| {
            request
                .write(writer, version)
                .map_err(|_| NativeFrameError::Unavailable)?;
            writer
                .write_all(b"\n")
                .map_err(|_| NativeFrameError::Unavailable)
        })
    }

    fn finish(
        mut self,
        write: impl FnOnce(&mut BoundedWriter<'_>) -> Result<(), NativeFrameError>,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        let capacity = self.bytes.capacity();
        let used = {
            let mut writer = BoundedWriter {
                bytes: &mut self.bytes,
                used: 0,
            };
            write(&mut writer)?;
            writer.used
        };
        self.bytes.truncate(used);
        let text = match String::from_utf8(std::mem::take(&mut *self.bytes)) {
            Ok(text) => text,
            Err(error) => {
                drop(Zeroizing::new(error.into_bytes()));
                return Err(NativeFrameError::Unavailable);
            }
        };
        let value = SecretValue::new(text);
        let result = self
            .storage
            .split_admitted(output_plan(capacity)?)?
            .initialize(|| value);
        // Any serializer error was dropped before finish returned or reached
        // this point; the diagnostic allowance is released after that lifetime.
        Ok(result)
    }
}

struct BoundedWriter<'a> {
    bytes: &'a mut [u8],
    used: usize,
}

impl io::Write for BoundedWriter<'_> {
    // formal: blocked — Convert the verified write refusal to the std::io::Write error. | writer_refuses_before_copy_and_retains_initialized_suffix
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        write_native_request(self.bytes, &mut self.used, bytes)
            .ok_or_else(|| io::ErrorKind::WriteZero.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// formal: blocked — Project the SecretValue owner layout into the verified output peak. | overflow_is_refused_before_storage_construction
fn output_plan(capacity: usize) -> Result<AllocationPlan, AdmissionRefusal> {
    crate::connections::ingress_plan(
        "native refresh request output",
        crate::rules::request_output_bytes(capacity, sizing::shared_owner_bytes::<SecretValue>()),
    )
}

// formal: blocked — Use the adapter's output plan and word layout to construct the verified encoding peak. | overflow_is_refused_before_storage_construction
fn request_plan(capacity: usize) -> Result<AllocationPlan, AdmissionRefusal> {
    crate::connections::ingress_plan(
        "native refresh request encoding",
        crate::rules::request_encoding_bytes(
            output_plan(capacity)?.requested_bytes(),
            size_of::<usize>(),
        ),
    )
}

#[cfg(test)]
#[path = "native_codex_ingress_request_tests.rs"]
mod tests;
