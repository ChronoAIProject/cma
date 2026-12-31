use url::Url;

use crate::AdapterError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NativeRuntimeIdentity {
    pub epoch: u64,
    pub sandbox_id: Option<String>,
    pub request_sha256: Option<String>,
}

const MAX_ENDPOINT_BYTES: usize = 2_048;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeRequest {
    Control,
    Mutation,
    StopOrPurge,
}

/// A provider proxy prefix resolved to the schemes trusted by configuration.
#[derive(Clone)]
pub(super) struct RuntimeEndpoint {
    base: Url,
    secure: bool,
    control_token: Option<String>,
    accept: Option<&'static str>,
    native_request: NativeRequest,
    sandbox_owner: Option<(&'static str, http::HeaderValue)>,
    startup_receiver: bool,
    native_identity: Option<NativeRuntimeIdentity>,
    native_binding: Option<(crate::RuntimeHandle, crate::agent_sandbox::PodBinding)>,
    direct_receiver: Option<(crate::RuntimeHandle, crate::RetirementPod)>,
}

impl RuntimeEndpoint {
    pub(super) fn parse(provider_base: &str, advertised: &str) -> crate::Result<Self> {
        let configured = Url::parse(provider_base)
            .map_err(|_| rejected("the provider base URL is not absolute"))?;
        let (http_scheme, secure) = match configured.scheme() {
            "http" => ("http", false),
            "https" => ("https", true),
            _ => return Err(rejected("the provider base URL scheme is not supported")),
        };
        if advertised.is_empty()
            || advertised.len() > MAX_ENDPOINT_BYTES
            || advertised
                .chars()
                .any(|character| character.is_control() || character.is_whitespace())
            || advertised.starts_with("//")
        {
            return Err(rejected(
                "the provider endpoint is not a valid proxy address",
            ));
        }

        let explicit_scheme = advertised.split_once("://").map(|(scheme, _)| scheme);
        let mut parsed = match explicit_scheme {
            Some(scheme)
                if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") =>
            {
                Url::parse(advertised)
                    .map_err(|_| rejected("the provider endpoint is malformed"))?
            }
            Some(_) => {
                return Err(rejected("the provider endpoint scheme is not supported"));
            }
            None => {
                if advertised
                    .get(..5)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http:"))
                    || advertised
                        .get(..6)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https:"))
                {
                    return Err(rejected("the provider endpoint scheme is not supported"));
                }
                Url::parse(&format!("{http_scheme}://{advertised}"))
                    .map_err(|_| rejected("the provider endpoint is malformed"))?
            }
        };
        if parsed.host().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || parsed.cannot_be_a_base()
        {
            return Err(rejected(
                "the provider endpoint contains an invalid authority or suffix",
            ));
        }
        parsed
            .set_scheme(http_scheme)
            .map_err(|_| rejected("the provider endpoint scheme could not be normalized"))?;
        Ok(Self {
            base: parsed,
            secure,
            control_token: None,
            accept: None,
            native_request: NativeRequest::Control,
            sandbox_owner: None,
            startup_receiver: false,
            native_binding: None,
            native_identity: None,
            direct_receiver: None,
        })
    }

    pub(super) fn with_control_token(mut self, token: String) -> Self {
        self.control_token = Some(token);
        self
    }

    pub(super) fn control_token(&self) -> Option<&str> {
        self.control_token.as_deref()
    }

    pub(super) fn with_accept(mut self, accept: &'static str) -> Self {
        self.accept = Some(accept);
        self
    }

    pub(super) fn accept(&self) -> Option<&'static str> {
        self.accept
    }

    pub(super) fn with_sandbox_owner(mut self, header: (&'static str, http::HeaderValue)) -> Self {
        self.sandbox_owner = Some(header);
        self
    }

    // formal: no decision — Carry the challenge's startup receiver opt-in.
    pub(super) fn with_startup_receiver(mut self, startup_receiver: bool) -> Self {
        self.startup_receiver = startup_receiver;
        self
    }

    // formal: no decision — Return the challenge header flag unchanged.
    pub(super) fn startup_receiver(&self) -> bool {
        self.startup_receiver
    }

    pub(super) fn sandbox_owner(&self) -> Option<(&'static str, http::HeaderValue)> {
        self.sandbox_owner.clone()
    }

    pub(super) fn for_mutation(mut self, mutation: Option<&super::HostedMutation>) -> Self {
        self.native_request = match mutation {
            Some(super::HostedMutation::Stop(_) | super::HostedMutation::PurgeSlot(_)) => {
                NativeRequest::StopOrPurge
            }
            _ => NativeRequest::Mutation,
        };
        self
    }

    pub(super) fn expects_mutation_response(&self) -> bool {
        self.native_request != NativeRequest::Control
    }

    pub(super) fn requires_slot_binding(&self) -> bool {
        self.native_request == NativeRequest::StopOrPurge
    }

    pub(super) fn with_native_binding(
        mut self,
        handle: crate::RuntimeHandle,
        binding: crate::agent_sandbox::PodBinding,
    ) -> Self {
        self.native_binding = Some((handle, binding));
        self
    }

    pub(super) fn native_binding(
        &self,
    ) -> Option<&(crate::RuntimeHandle, crate::agent_sandbox::PodBinding)> {
        self.native_binding.as_ref()
    }

    pub(super) fn with_direct_receiver(
        mut self,
        handle: &crate::RuntimeHandle,
        binding: &crate::agent_sandbox::PodBinding,
    ) -> Self {
        self.direct_receiver = crate::RetirementPod::try_from(binding)
            .ok()
            .map(|pod| (handle.clone(), pod));
        self
    }

    pub(super) fn retirement_receiver(
        &self,
    ) -> Option<(crate::RuntimeHandle, crate::RetirementPod)> {
        self.native_binding
            .as_ref()
            .and_then(|(handle, binding)| {
                crate::RetirementPod::try_from(binding)
                    .ok()
                    .map(|pod| (handle.clone(), pod))
            })
            .or_else(|| self.direct_receiver.clone())
    }

    pub(super) fn with_native_identity(mut self, identity: NativeRuntimeIdentity) -> Self {
        self.native_identity = Some(identity);
        self
    }

    pub(super) fn native_identity(&self) -> Option<&NativeRuntimeIdentity> {
        self.native_identity.as_ref()
    }

    pub(super) fn control(&self) -> crate::Result<Url> {
        self.with_path(&["runtime", "control"], false)
    }

    pub(super) fn open_notice(&self) -> crate::Result<Url> {
        self.with_path(&["runtime", "agents", "open-notice"], false)
    }

    pub(super) fn v4_mutation(&self, mutation: &super::HostedMutation) -> crate::Result<Url> {
        use super::HostedMutation::*;
        use crate::wire::v4::{
            BOOTSTRAP_PREPARED_RUNTIME_PATH, BOOTSTRAP_RUNTIME_PATH, INITIALIZE_WORKSPACE_PATH,
            OPEN_AGENT_COMPLETE_PATH, PURGE_AGENT_SLOT_PATH, REMOVE_WORKSPACE_PATH,
            RESTORE_AND_REOPEN_BATCH_PATH,
        };
        let path = match mutation {
            Bootstrap(_) => BOOTSTRAP_RUNTIME_PATH,
            BootstrapPrepared(_) => BOOTSTRAP_PREPARED_RUNTIME_PATH,
            InitializeWorkspace(_) => INITIALIZE_WORKSPACE_PATH,
            RemoveWorkspace(_) => REMOVE_WORKSPACE_PATH,
            OpenComplete(_) => OPEN_AGENT_COMPLETE_PATH,
            PurgeSlot(_) => PURGE_AGENT_SLOT_PATH,
            RestoreAndReopen(_) => RESTORE_AND_REOPEN_BATCH_PATH,
            PrepareResources(_) | Restart(_) | Stop(_) | InstallSkill(_) | RotateCredential(_) => {
                return self.control()
            }
        };
        let slot = if let PurgeSlot(request) = mutation {
            let slot = request.request.slot.as_str();
            if slot.is_empty()
                || slot.len() > 64
                || slot.starts_with('.')
                || !slot
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
            {
                return Err(rejected("runtime purge slot is invalid"));
            }
            Some(slot)
        } else {
            None
        };
        let segments = path
            .trim_start_matches('/')
            .split('/')
            .map(|segment| match slot {
                Some(slot) if segment == "{slot}" => slot,
                _ => segment,
            });
        self.with_path_segments(segments, false)
    }

    pub(super) fn ownership(&self, agent: &str, action: &str) -> crate::Result<Url> {
        self.with_path(
            &["runtime", "agents", agent, "manager-ownership", action],
            false,
        )
    }

    pub(super) fn conversation(&self, agent_id: &str) -> crate::Result<Url> {
        self.with_path(&["runtime", "agents", agent_id, "conversation"], true)
    }

    pub(super) fn conversation_for_receipt(
        &self,
        identity: &super::HostedAttachmentIdentity,
    ) -> crate::Result<Url> {
        let mut url = self.conversation(identity.slot.as_str())?;
        let mut query = url.query_pairs_mut();
        query
            .append_pair("bootId", &identity.boot_id)
            .append_pair("rtOpId", &identity.rt_op_id)
            .append_pair("conversationId", identity.conversation_id.0.as_ref());
        if let Some(stream_id) = identity.stream_id {
            query.append_pair("streamId", &stream_id.to_string());
        }
        drop(query);
        Ok(url)
    }

    pub(super) fn conversation_for_capacity_recovery(
        &self,
        agent_id: &str,
        challenge: &str,
    ) -> crate::Result<Url> {
        let mut url = self.conversation(agent_id)?;
        url.query_pairs_mut()
            .append_pair("capacityRecoveryChallenge", challenge);
        Ok(url)
    }

    pub(super) fn capacity_recovery(&self, agent_id: &str) -> crate::Result<Url> {
        self.with_path(&["runtime", "agents", agent_id, "capacity-recovery"], false)
    }

    pub(super) fn stale_turn(&self, agent_id: &str, action: &str) -> crate::Result<Url> {
        self.with_path(
            &["runtime", "agents", agent_id, "stale-turn", action],
            false,
        )
    }

    pub(super) fn history(&self, agent_id: &str) -> crate::Result<Url> {
        self.with_path(&["runtime", "agents", agent_id, "history"], false)
    }

    pub(super) fn readiness(&self) -> crate::Result<Url> {
        self.with_path(&["readyz"], false)
    }

    pub(super) fn desktop(&self) -> crate::Result<Url> {
        self.with_path(&["runtime", "desktop"], true)
    }

    pub(super) fn desktop_ownership(&self, action: &str) -> crate::Result<Url> {
        self.with_path(&["runtime", "desktop", "ownership", action], false)
    }

    fn with_path(&self, suffix: &[&str], websocket: bool) -> crate::Result<Url> {
        self.with_path_segments(suffix.iter().copied(), websocket)
    }

    fn with_path_segments<'a>(
        &self,
        suffix: impl IntoIterator<Item = &'a str>,
        websocket: bool,
    ) -> crate::Result<Url> {
        let mut url = self.base.clone();
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| rejected("the provider endpoint cannot carry runtime paths"))?;
            segments.pop_if_empty();
            segments.extend(suffix);
        }
        if websocket {
            let scheme = if self.secure { "wss" } else { "ws" };
            url.set_scheme(scheme)
                .map_err(|_| rejected("the runtime WebSocket scheme could not be derived"))?;
        }
        Ok(url)
    }
}

fn rejected(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}

#[cfg(test)]
#[path = "provider_endpoint_tests.rs"]
mod tests;

impl std::fmt::Debug for RuntimeEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeEndpoint")
            .field("base", &self.base)
            .field("secure", &self.secure)
            .finish_non_exhaustive()
    }
}
