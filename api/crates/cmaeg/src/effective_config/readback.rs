use std::{env::VarError, time::Instant};

use cma_effective_config::readback::ReadbackProcess;
use cma_runtime_policy::Scope;

use super::{parsed_bool, registry};

pub(crate) fn configure(started: Instant) -> Result<Option<ReadbackProcess>, &'static str> {
    parsed_bool(&registry::CMAEG_EFFECTIVE_CONFIG_READBACK_ENABLED, parse)
        .map(|enabled| enabled.then(|| ReadbackProcess::new(Scope::EventGateway, started)))
}

fn parse(input: Result<String, VarError>) -> Result<bool, &'static str> {
    match input.as_deref() {
        Ok("true") => Ok(true),
        Ok("false") => Ok(false),
        Err(VarError::NotPresent) => Ok(false),
        _ => Err("CMAEG_EFFECTIVE_CONFIG_READBACK_ENABLED must be true or false"),
    }
}

pub(crate) struct SnapshotResponse;

impl utoipa::ToSchema for SnapshotResponse {}

impl utoipa::PartialSchema for SnapshotResponse {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        use utoipa::openapi::schema::{ObjectBuilder, Type};

        let readback: utoipa::openapi::Schema = serde_json::from_value(
            cma_effective_config::readback::readback_schema(Scope::EventGateway),
        )
        .expect("shared readback schema must be representable in OpenAPI");
        ObjectBuilder::new()
            .schema_type(Type::Object)
            .description(Some("Version 1 startup configuration"))
            .property("readback_v1", readback)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_is_strict_and_defaults_off() {
        assert_eq!(parse(Err(VarError::NotPresent)), Ok(false));
        assert_eq!(parse(Ok("false".into())), Ok(false));
        assert_eq!(parse(Ok("true".into())), Ok(true));
        for value in ["TRUE", " true", "", "1"] {
            assert!(parse(Ok(value.into())).is_err());
        }
        assert!(parse(Err(VarError::NotUnicode("fixture".into()))).is_err());
    }
}
