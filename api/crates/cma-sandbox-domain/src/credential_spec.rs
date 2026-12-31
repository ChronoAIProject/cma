use crate::binding::endpoint::tool_endpoint_rule;
use crate::binding::validation::{binding_digest_byte, binding_id_byte};

verus! {

pub open spec fn credential_managed_rule(source: &SandboxCredentialSource, result: bool) -> bool {
    result <==> source is Managed || source is ManagedConnection
}

pub open spec fn credential_source_rule(source: &SandboxCredentialSource, result: bool) -> bool {
    result <==> match source {
        SandboxCredentialSource::Managed | SandboxCredentialSource::ManagedConnection { .. } => true,
        SandboxCredentialSource::Provided { key_sha256 } => {
            let digest = vstd::utf8::encode_utf8(key_sha256@);
            &&& digest.len() == 64
            &&& forall|i: int| 0 <= i < digest.len() ==> binding_digest_byte(#[trigger] digest[i])
        },
        SandboxCredentialSource::Binding { binding_id, tool_endpoint } => {
            let id = vstd::utf8::encode_utf8(binding_id@);
            &&& 1 <= id.len() <= 128
            &&& forall|i: int| 0 <= i < id.len() ==> binding_id_byte(#[trigger] id[i])
            &&& match tool_endpoint {
                None => true,
                Some(value) => tool_endpoint_rule(value@, true),
            }
        },
    }
}

pub open spec fn receipt_byte(source: &SandboxCredentialSource, index: int, byte: u8) -> bool {
    if index < 9 {
        byte == vstd::utf8::encode_utf8("provided-"@)[index]
    } else {
        match source {
            SandboxCredentialSource::Provided { key_sha256 } =>
                byte == vstd::utf8::encode_utf8(key_sha256@)[index - 9],
            _ => binding_digest_byte(byte),
        }
    }
}

pub open spec fn credential_receipt_rule(
    source: &SandboxCredentialSource, authority: &SandboxCredentialAuthority, result: bool,
) -> bool {
    let bytes = vstd::utf8::encode_utf8(authority.provider_key_id@);
    result <==> if source is Managed || source is ManagedConnection {
        authority.expires_at@.len() > 0
    } else {
        &&& credential_source_rule(source, true)
        &&& authority.provider_state_version == 1
        &&& authority.expires_at@.len() == 0
        &&& bytes.len() == 73
        &&& forall |i: int| 0 <= i < bytes.len() ==> receipt_byte(source, i, #[trigger] bytes[i])
    }
}

pub open spec fn credential_default_managed_rule(source: &SandboxCredentialSource, result: bool) -> bool {
    result <==> source is Managed
}

pub open spec fn credential_initial_connection_rule(
    source: &SandboxCredentialSource, result: Option<&InitialServiceConnection>,
) -> bool {
    result == match source {
        SandboxCredentialSource::ManagedConnection { initial } => Some(initial),
        _ => None,
    }
}

}
