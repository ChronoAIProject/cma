//! Fixed request bytes for the future qualified native refresh worker.

use std::io::{self, Write as _};

use layer3_adapter::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy,
    IngressWorkScope, ReservationBundle, SharedOwned,
};
use serde::Serialize;
use zeroize::Zeroizing;

use super::{ingress_protocol::NativeFrameError, SecretValue};

use crate::rules::{
    native_request_bytes, native_request_suffix, native_request_wire, owned_payload,
    write_native_request, NativeRefreshRequest, NativeRequestWire,
};

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "native refresh request qualification pending")
)]
impl NativeRefreshRequest {
    // formal: core — Compute the exact request bound before admitting and encoding the original request. | rules::native_request_bytes
    pub(super) fn encode_owned(
        self,
        source: &IngressWorkScope,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        let version = env!("CARGO_PKG_VERSION");
        let capacity = self.maximum_bytes(version)?;
        RequestBuffer::admit(source, policy, capacity)?.encode(self, version)
    }

    // formal: blocked — str::as_bytes exposes the version for the checked request bound. The ingress adapter supplies AdmissionRefusal::InvalidPlan for overflow. | maximum_bound_includes_exact_version_escapes_and_final_lf
    fn maximum_bytes(self, version: &str) -> Result<usize, AdmissionRefusal> {
        native_request_bytes(self, version.as_bytes()).ok_or(AdmissionRefusal::InvalidPlan {
            phase: "native refresh request layout",
        })
    }

    // formal: core — Serialize the selected wire variant with its exact fields. | rules::native_request_wire
    fn write(self, writer: &mut BoundedWriter<'_>, version: &str) -> serde_json::Result<()> {
        #[cfg(test)]
        tests::SERIALIZER_ENTRIES.with(|entries| entries.set(entries.get() + 1));
        match native_request_wire(self, version) {
            NativeRequestWire::Initialize {
                id,
                method,
                client_name,
                version,
                experimental_api,
            } => serde_json::to_writer(
                writer,
                &Request {
                    id,
                    method,
                    params: Initialize {
                        client_info: ClientInfo {
                            name: client_name,
                            version,
                        },
                        capabilities: Capabilities { experimental_api },
                    },
                },
            ),
            NativeRequestWire::Initialized { method } => {
                serde_json::to_writer(writer, &Notification { method })
            }
            NativeRequestWire::ReadAccount {
                id,
                method,
                refresh_token,
            } => serde_json::to_writer(
                writer,
                &Request {
                    id,
                    method,
                    params: ReadAccount { refresh_token },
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
    // formal: core — Refuse foreign domains before admitting the bounded request backing. | rules::owned_payload
    fn admit(
        source: &IngressWorkScope,
        policy: &IngressOwnershipPolicy,
        capacity: usize,
    ) -> Result<Self, NativeFrameError> {
        owned_payload(source.shares_custody_domain(policy), source).ok_or(
            AdmissionRefusal::InvalidPlan {
                phase: "native refresh request ownership",
            },
        )?;
        let storage = policy.admit(IngressClass::Data, request_plan(capacity)?)?;
        Ok(Self {
            bytes: Zeroizing::new(vec![0; capacity]),
            storage,
        })
    }

    // formal: core — Append the exact terminator only after serializer success. | rules::native_request_suffix
    fn encode(
        self,
        request: NativeRefreshRequest,
        version: &str,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        self.finish(|writer| {
            let suffix = native_request_suffix(request.write(writer, version))
                .map_err(|_| NativeFrameError::Unavailable)?;
            writer
                .write_all(&[suffix])
                .map_err(|_| NativeFrameError::Unavailable)
        })
    }

    // formal: core — Return the original UTF-8 bytes with their exact output allowance after encoding. | rules::request_output_bytes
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

    // formal: no decision — The memory sink has no data to flush.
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
