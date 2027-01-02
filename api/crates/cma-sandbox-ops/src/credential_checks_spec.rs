use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn digest_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn credential_digest_shape(bytes: Seq<u8>) -> bool {
    bytes.len() == 64 && forall |i: int| 0 <= i < bytes.len()
        ==> digest_byte(#[trigger] bytes[i])
}

pub open spec fn valid_endpoint_facts(bytes: usize, whitespace: bool, control: bool) -> bool {
    1 <= bytes <= 4096 && !whitespace && !control
}

pub open spec fn supplied_authority_matches(
    source: MaterialSource,
    authority: SourceAuthority,
    has_route: bool,
    observed: SourceObservations,
) -> bool {
    let prefix = seq![112u8, 114u8, 111u8, 118u8, 105u8, 100u8, 101u8, 100u8, 45u8];
    let provider = authority.provider_id.spec_bytes();
    let supplied = prefix.is_prefix_of(provider) && authority.version == 1
        && authority.expiry@.len() == 0 && !has_route;
    supplied && match source {
            MaterialSource::Binding { .. } => {
                let binding = observed.binding->0;
                binding.valid_id
                    && (binding.endpoint->0 is None || valid_endpoint_facts(
                        (binding.endpoint->0->0).0, (binding.endpoint->0->0).1, (binding.endpoint->0->0).2))
                    && credential_digest_shape(provider.skip(9))
            },
            MaterialSource::Provided { key_sha256 } =>
                provider.skip(9) == key_sha256.spec_bytes()
                    && credential_digest_shape(key_sha256.spec_bytes()),
            _ => source is Binding || source is Provided,
    }
}

pub open spec fn credential_source_result(
    source: MaterialSource,
    authority: SourceAuthority,
    has_route: bool,
    observed: SourceObservations,
    result: SourceAction,
) -> bool {
    if source is Managed || source is ManagedConnection {
        if authority.expiry@.len() == 0 {
            result is Refuse
        } else if !has_route {
            result is Accept
        } else if observed.valid_route is None {
            result is ValidateRoute
        } else {
            (result is Accept <==> observed.valid_route->0)
                && (result is Refuse <==> !observed.valid_route->0)
        }
    } else if source is Binding && observed.binding is None {
        match (source, result) {
            (MaterialSource::Binding { id, .. }, SourceAction::ReadBindingId(read_id)) => id == read_id,
            _ => !(source is Binding) && result is ReadBindingId,
        }
    } else if source is Binding && observed.binding->0.valid_id && observed.binding->0.endpoint is None {
        match (source, result) {
            (MaterialSource::Binding { tool_endpoint, .. }, SourceAction::ReadBindingEndpoint(endpoint)) =>
                tool_endpoint == endpoint,
            _ => !(source is Binding) && result is ReadBindingEndpoint,
        }
    } else {
        if !supplied_authority_matches(source, authority, has_route, observed) {
            result is Refuse
        } else if observed.digest is None {
            result is DigestValue
        } else {
            (result is Accept <==> observed.digest->0.spec_bytes() == authority.provider_id.spec_bytes().skip(9))
                && (result is Refuse <==> observed.digest->0.spec_bytes() != authority.provider_id.spec_bytes().skip(9))
        }
    }
}

pub open spec fn credential_connection_result(
    input: ConnectionInputs,
    valid_route: Option<bool>,
    repository: Option<Option<(&str, bool)>>,
    result: ConnectionAction,
) -> bool {
    let selected = if input.revised is Some {
        input.revised->0
    } else if input.initial is Some {
        Some((input.initial->0.service, input.initial->0.id))
    } else {
        None
    };
    let exact_route = selected is Some && input.route_id is Some
        && (selected->0).0@ == input.github@ && (selected->0).1@ == input.route_id->0@;
    let has_initial = input.initial is Some && selected is Some
        && (selected->0).0@ == input.initial->0.service@
        && (selected->0).1@ == input.initial->0.id@;
    if selected is None && input.route_id is None {
        result is Accept
    } else if !exact_route {
        result is Refuse
    } else if valid_route is None {
        result is ValidateRoute
    } else if !valid_route->0 {
        result is Refuse
    } else if repository is None {
        result is ReadRepository
    } else {
        let matches_repository = if has_initial {
            repository->0 is Some
                && (repository->0->0).0@ == input.initial->0.repository@
                && (repository->0->0).1 == input.initial->0.public_write
        } else {
            repository->0 is None
        };
        (result is Accept <==> matches_repository) && (result is Refuse <==> !matches_repository)
    }
}

}
