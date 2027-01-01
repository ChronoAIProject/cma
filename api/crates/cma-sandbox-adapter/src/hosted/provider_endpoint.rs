use url::Url;

use cma_runtime_wire::{runtime::RuntimeHandle, runtime_failure::WireValueError};
use cma_sandbox_contract::agent_sandbox::model_pod_binding::PodBinding;
use std::marker::PhantomData;

use super::provider_endpoint_policy::{
    advertised_proxy, configured_http_secure, endpoint_authority_allowed, endpoint_native_flags,
    endpoint_receiver, endpoint_scheme, mutation_path, native_request_kind, AdvertisedProxy,
    NativeRequest, ProviderMutationRoute,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeRuntimeIdentity {
    pub epoch: u64,
    pub sandbox_id: Option<String>,
    pub request_sha256: Option<String>,
}

/// A provider proxy prefix resolved to the schemes trusted by configuration.
#[derive(Clone)]
pub struct RuntimeEndpoint<Retirement, Error> {
    base: Url,
    secure: bool,
    control_token: Option<String>,
    accept: Option<&'static str>,
    native_request: NativeRequest,
    sandbox_owner: Option<(&'static str, http::HeaderValue)>,
    startup_receiver: bool,
    native_identity: Option<NativeRuntimeIdentity>,
    native_binding: Option<(RuntimeHandle, PodBinding)>,
    direct_receiver: Option<(RuntimeHandle, Retirement)>,
    error: PhantomData<fn() -> Error>,
}

impl<Retirement, Error> RuntimeEndpoint<Retirement, Error>
where
    Retirement: Clone + for<'a> TryFrom<&'a PodBinding>,
    Error: From<WireValueError>,
{
    // formal: blocked — Resolve the original provider and advertised address. | URL parsing and normalization | Call provider_address_text_allowed and advertised_proxy on the actual advertised text, then apply endpoint_authority_allowed to the parsed URL. | provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
    pub fn parse(provider_base: &str, advertised: &str) -> Result<Self, Error> {
        let configured = Url::parse(provider_base)
            .map_err(|_| Self::rejected("the provider base URL is not absolute"))?;
        let secure = configured_http_secure(configured.scheme())
            .ok_or_else(|| Self::rejected("the provider base URL scheme is not supported"))?;
        let http_scheme = endpoint_scheme(secure, false);
        if !crate::hosted_provider_address_policy::provider_address_text_allowed(advertised) {
            return Err(Self::rejected(
                "the provider endpoint is not a valid proxy address",
            ));
        }

        let explicit_scheme = advertised.split_once("://").map(|(scheme, _)| scheme);
        let mut parsed = match advertised_proxy(explicit_scheme, advertised.as_bytes()) {
            AdvertisedProxy::Explicit => Url::parse(advertised)
                .map_err(|_| Self::rejected("the provider endpoint is malformed"))?,
            AdvertisedProxy::Refused => {
                return Err(Self::rejected(
                    "the provider endpoint scheme is not supported",
                ));
            }
            AdvertisedProxy::Relative => Url::parse(&format!("{http_scheme}://{advertised}"))
                .map_err(|_| Self::rejected("the provider endpoint is malformed"))?,
        };
        if !endpoint_authority_allowed(
            parsed.host().is_some(),
            parsed.username(),
            parsed.password().is_some(),
            parsed.query().is_some(),
            parsed.fragment().is_some(),
            parsed.cannot_be_a_base(),
        ) {
            return Err(Self::rejected(
                "the provider endpoint contains an invalid authority or suffix",
            ));
        }
        parsed
            .set_scheme(http_scheme)
            .map_err(|_| Self::rejected("the provider endpoint scheme could not be normalized"))?;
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
            error: PhantomData,
        })
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn with_control_token(mut self, token: String) -> Self {
        self.control_token = Some(token);
        self
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn control_token(&self) -> Option<&str> {
        self.control_token.as_deref()
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn with_accept(mut self, accept: &'static str) -> Self {
        self.accept = Some(accept);
        self
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn accept(&self) -> Option<&'static str> {
        self.accept
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn with_sandbox_owner(mut self, header: (&'static str, http::HeaderValue)) -> Self {
        self.sandbox_owner = Some(header);
        self
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn sandbox_owner(&self) -> Option<(&'static str, http::HeaderValue)> {
        self.sandbox_owner.clone()
    }

    // formal: no decision — Carry the challenge's startup receiver opt-in.
    pub fn with_startup_receiver(mut self, startup_receiver: bool) -> Self {
        self.startup_receiver = startup_receiver;
        self
    }

    // formal: no decision — Return the challenge header flag unchanged.
    pub fn startup_receiver(&self) -> bool {
        self.startup_receiver
    }

    // formal: core — Set the original native mutation lane from the actual operation. | provider_endpoint_policy::native_request_kind
    pub fn for_mutation(mut self, mutation: Option<ProviderMutationRoute<'_>>) -> Self {
        self.native_request = native_request_kind(mutation);
        self
    }

    // formal: core — Project the rule-selected flags for the actual native request kind. | provider_endpoint_policy::endpoint_native_flags
    pub fn expects_mutation_response(&self) -> bool {
        endpoint_native_flags(self.native_request).0
    }

    // formal: core — Project the rule-selected flags for the actual native request kind. | provider_endpoint_policy::endpoint_native_flags
    pub fn requires_slot_binding(&self) -> bool {
        endpoint_native_flags(self.native_request).1
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn with_native_binding(mut self, handle: RuntimeHandle, binding: PodBinding) -> Self {
        self.native_binding = Some((handle, binding));
        self
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn native_binding(&self) -> Option<&(RuntimeHandle, PodBinding)> {
        self.native_binding.as_ref()
    }

    // formal: blocked — Capture the original converted direct receiver. | Provider PodBinding conversion | Carry only the conversion output and the original runtime handle. | provider_endpoint::native_receiver_prefers_converted_binding_and_preserves_direct_fallback
    pub fn with_direct_receiver(mut self, handle: &RuntimeHandle, binding: &PodBinding) -> Self {
        self.direct_receiver = Retirement::try_from(binding)
            .ok()
            .map(|pod| (handle.clone(), pod));
        self
    }

    // formal: blocked — Prefer the converted native receiver then use the original direct fallback. | Provider PodBinding conversion | Apply endpoint_receiver to the actual conversion and direct receiver. | provider_endpoint::native_receiver_prefers_converted_binding_and_preserves_direct_fallback
    pub fn retirement_receiver(&self) -> Option<(RuntimeHandle, Retirement)> {
        let native = self.native_binding.as_ref().and_then(|(handle, binding)| {
            Retirement::try_from(binding)
                .ok()
                .map(|pod| (handle.clone(), pod))
        });
        match endpoint_receiver(native, self.direct_receiver.as_ref()) {
            Ok(native) => Some(native),
            Err(direct) => direct.cloned(),
        }
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn with_native_identity(mut self, identity: NativeRuntimeIdentity) -> Self {
        self.native_identity = Some(identity);
        self
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn native_identity(&self) -> Option<&NativeRuntimeIdentity> {
        self.native_identity.as_ref()
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn control(&self) -> Result<Url, Error> {
        self.with_path(&["runtime", "control"], false)
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn open_notice(&self) -> Result<Url, Error> {
        self.with_path(&["runtime", "agents", "open-notice"], false)
    }

    // formal: blocked — Render the original checked mutation path and slot. | URL segment encoder | Apply mutation_path and path_component to the actual operation and use the original percent encoding. | provider_endpoint::mutation_path_keeps_lane_and_exact_slot
    pub fn v4_mutation(&self, mutation: ProviderMutationRoute<'_>) -> Result<Url, Error> {
        let (path, slot) = mutation_path(mutation);
        if let Some(slot) = slot {
            if !crate::exchange_policy::path_component(slot.as_bytes()) {
                return Err(Self::rejected("runtime purge slot is invalid"));
            }
        }
        let segments = path
            .trim_start_matches('/')
            .split('/')
            .map(|segment| match slot {
                Some(slot) if segment == "{slot}" => slot,
                _ => segment,
            });
        self.with_path_segments(segments, false)
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn ownership(&self, agent: &str, action: &str) -> Result<Url, Error> {
        self.with_path(
            &["runtime", "agents", agent, "manager-ownership", action],
            false,
        )
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn conversation(&self, agent_id: &str) -> Result<Url, Error> {
        self.with_path(&["runtime", "agents", agent_id, "conversation"], true)
    }

    // formal: blocked — Encode the original receipt values into the conversation query. | URL query encoder | Append the original required values and any observed stream. | provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
    pub fn conversation_for_receipt(
        &self,
        slot: &str,
        boot: &str,
        operation: &str,
        conversation: &str,
        stream: Option<uuid::Uuid>,
    ) -> Result<Url, Error> {
        let mut url = self.conversation(slot)?;
        let mut query = url.query_pairs_mut();
        query
            .append_pair("bootId", boot)
            .append_pair("rtOpId", operation)
            .append_pair("conversationId", conversation);
        if let Some(stream) = stream {
            query.append_pair("streamId", &stream.to_string());
        }
        drop(query);
        Ok(url)
    }

    // formal: blocked — Encode the exact capacity recovery challenge. | URL query encoder | Append the supplied challenge to the original conversation path. | provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
    pub fn conversation_for_capacity_recovery(
        &self,
        agent_id: &str,
        challenge: &str,
    ) -> Result<Url, Error> {
        let mut url = self.conversation(agent_id)?;
        url.query_pairs_mut()
            .append_pair("capacityRecoveryChallenge", challenge);
        Ok(url)
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn capacity_recovery(&self, agent_id: &str) -> Result<Url, Error> {
        self.with_path(&["runtime", "agents", agent_id, "capacity-recovery"], false)
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn stale_turn(&self, agent_id: &str, action: &str) -> Result<Url, Error> {
        self.with_path(
            &["runtime", "agents", agent_id, "stale-turn", action],
            false,
        )
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn history(&self, agent_id: &str) -> Result<Url, Error> {
        self.with_path(&["runtime", "agents", agent_id, "history"], false)
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn readiness(&self) -> Result<Url, Error> {
        self.with_path(&["readyz"], false)
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn desktop(&self) -> Result<Url, Error> {
        self.with_path(&["runtime", "desktop"], true)
    }

    // formal: no decision — Store, borrow or forward the original endpoint field or fixed path segments.
    pub fn desktop_ownership(&self, action: &str) -> Result<Url, Error> {
        self.with_path(&["runtime", "desktop", "ownership", action], false)
    }

    // formal: blocked — Pass the complete path segments through the original URL encoder. | URL segment encoder | Append the exact suffix using with_path_segments. | provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
    fn with_path(&self, suffix: &[&str], websocket: bool) -> Result<Url, Error> {
        self.with_path_segments(suffix.iter().copied(), websocket)
    }

    // formal: blocked — Extend the original proxy path and select its scheme. | URL segment encoder | Pass the whole suffix to the URL parser and select the checked WebSocket scheme. | provider_endpoint::proxy_preserves_scheme_and_rejects_authority_suffixes
    fn with_path_segments<'a>(
        &self,
        suffix: impl IntoIterator<Item = &'a str>,
        websocket: bool,
    ) -> Result<Url, Error> {
        let mut url = self.base.clone();
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| Self::rejected("the provider endpoint cannot carry runtime paths"))?;
            segments.pop_if_empty();
            segments.extend(suffix);
        }
        if websocket {
            let scheme = endpoint_scheme(self.secure, true);
            url.set_scheme(scheme)
                .map_err(|_| Self::rejected("the runtime WebSocket scheme could not be derived"))?;
        }
        Ok(url)
    }
    // formal: no decision — Construct the original fixed rejection and preserve its detail.
    fn rejected(detail: &str) -> Error {
        WireValueError::Rejected(detail.into()).into()
    }
}

impl<Retirement, Error> std::fmt::Debug for RuntimeEndpoint<Retirement, Error> {
    // formal: no decision — Format the original non-secret proxy address and scheme.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeEndpoint")
            .field("base", &self.base)
            .field("secure", &self.secure)
            .finish_non_exhaustive()
    }
}
