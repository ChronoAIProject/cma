use cma_sandbox_domain::credential::{SandboxCredentialAuthority, SandboxCredentialSource};
use vstd::prelude::*;

verus! {

pub fn check_credential_managed(source: &SandboxCredentialSource)
    requires source is ManagedConnection,
{
    let managed = source.is_managed();
    let supplied = SandboxCredentialSource::Provided { key_sha256: String::new() }.is_managed();
    assert(managed && !supplied); // checks credential_managed_rule with credential_source_client::check_credential_managed in credential_source::launch_credential_source_is_exact
}

pub open spec fn supplied_digest(source: &SandboxCredentialSource) -> Seq<char> {
    match source {
        SandboxCredentialSource::Provided { key_sha256 } => key_sha256@,
        _ => Seq::empty(),
    }
}

pub fn check_credential_source(source: &SandboxCredentialSource)
    requires source is Provided,
        vstd::utf8::encode_utf8(supplied_digest(source)).len() == 64,
        forall|i: int| 0 <= i < 64 ==>
            #[trigger] vstd::utf8::encode_utf8(supplied_digest(source))[i] == b'a',
{
    let valid = source.validate();
    let empty = SandboxCredentialSource::Provided { key_sha256: String::new() }.validate();
    assert(valid && !empty); // checks credential_source_rule with credential_source_client::check_credential_source in credential_source::launch_credential_source_is_exact
}

pub fn check_credential_receipt(
    source: &SandboxCredentialSource, authority: &SandboxCredentialAuthority,
)
    requires
        source is Provided,
        vstd::utf8::encode_utf8(supplied_digest(source)).len() == 64,
        forall|i: int| 0 <= i < 64 ==>
            #[trigger] vstd::utf8::encode_utf8(supplied_digest(source))[i] == b'a',
        authority.provider_state_version == 2,
        authority.expires_at@.len() == 0,
        vstd::utf8::encode_utf8(authority.provider_key_id@) ==
            vstd::utf8::encode_utf8("provided-"@) + vstd::utf8::encode_utf8(supplied_digest(source)),
{
    let wrong_version = source.accepts(authority);
    proof {
        reveal_strlit("provided-");
        vstd::string::is_ascii_spec_bytes("provided-");
    }
    assert(!wrong_version); // checks credential_receipt_rule with credential_source_client::check_credential_receipt in credential_source::launch_credential_receipt_matches_source
}

pub fn check_default_managed(source: &SandboxCredentialSource)
    requires source is ManagedConnection,
{
    let default = SandboxCredentialSource::Managed.is_default_managed();
    let active = source.is_default_managed();
    assert(default && !active); // checks credential_default_managed_rule with credential_source_client::check_default_managed in credential_source::default_omission_and_retained_connection_follow_the_source
}

pub fn check_initial_connection(source: &SandboxCredentialSource)
    requires source is ManagedConnection,
{
    let observed = source.initial_connection();
    let expected = match source {
        SandboxCredentialSource::ManagedConnection { initial } => Some(initial),
        _ => None,
    };
    assert(observed == expected); // checks credential_initial_connection_rule with credential_source_client::check_initial_connection in credential_source::default_omission_and_retained_connection_follow_the_source
}

}
