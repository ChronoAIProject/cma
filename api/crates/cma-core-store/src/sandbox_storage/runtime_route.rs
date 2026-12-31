//! The durable provider route of one Sandbox generation.
use layer3_adapter::{provider_request_digest, AdapterError};
use mongodb::bson::{doc, Document};

pub mod rules;
pub use rules::Backend;
use rules::{
    allocation_backend, allocation_choice, backend_label, recorded_backend, runtime_backend,
    stored_generation,
};

impl Backend {
    // formal: core — Select the provider of a new allocation from the allocation choice. | sandbox_storage::runtime_route::rules::allocation_backend
    pub fn from_allocation_choice(agent_sandbox: bool) -> Self {
        allocation_backend(agent_sandbox)
    }

    // formal: core — Read the provider of an existing runtime from the first bytes of its id. | sandbox_storage::runtime_route::rules::runtime_backend
    pub fn from_runtime_id(runtime_id: &str) -> Self {
        runtime_backend(runtime_id)
    }

    // formal: core — Return the allocation choice that a provider stands for. | sandbox_storage::runtime_route::rules::allocation_choice
    pub fn is_agent_sandbox(self) -> bool {
        allocation_choice(self)
    }

    // formal: core — Store each provider under its recorded label. | sandbox_storage::runtime_route::rules::backend_label
    fn as_str(self) -> &'static str {
        backend_label(self)
    }
}

// formal: core — Read one of the two recorded providers, and refuse every other row. | sandbox_storage::runtime_route::rules::recorded_backend
pub fn read_backend(row: &Document) -> layer3_adapter::Result<Backend> {
    recorded_backend(row.get_str("backend").ok())
        .ok_or_else(|| AdapterError::Rejected("invalid recorded runtime provider".into()))
}

pub struct RouteKey<'a> {
    id: String,
    deployment: &'a str,
    sandbox: &'a str,
    generation: u64,
}

impl<'a> RouteKey<'a> {
    // formal: no decision — Digest the deployment, Sandbox and generation into the existing row id.
    pub fn new(
        deployment: &'a str,
        sandbox: &'a str,
        generation: u64,
    ) -> layer3_adapter::Result<Self> {
        Ok(Self {
            id: provider_request_digest(&(deployment, sandbox, generation))?,
            deployment,
            sandbox,
            generation,
        })
    }

    // formal: no decision — Address the row by its id.
    pub fn filter(&self) -> Document {
        doc! {"_id": &self.id}
    }

    // formal: no decision — Hand out the row id.
    pub fn into_id(self) -> String {
        self.id
    }

    // formal: core — Write the first route only for a generation inside the stored width. | sandbox_storage::runtime_route::rules::stored_generation
    pub fn insert_fields(&self, backend: Backend) -> layer3_adapter::Result<Document> {
        let generation = stored_generation(self.generation)
            .ok_or_else(|| AdapterError::Rejected("runtime generation is out of range".into()))?;
        Ok(doc! {
            "document_schema_version": 1_i64,
            "sandbox_id": self.sandbox,
            "generation": generation,
            "deployment": self.deployment,
            "backend": backend.as_str()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_route_key_and_insert_fields_match_v1() {
        let key = RouteKey::new("fixture", "sbx_fixture", 7).unwrap();
        assert_eq!(
            key.filter(),
            doc! {"_id": "46967dc86922b585b60de967dbf4b3af0d7604a6ea81b946b376a985190b192f"}
        );
        for (backend, serialized) in [
            (Backend::AgentSandbox, "agent-sandbox"),
            (Backend::Opensandbox, "opensandbox"),
        ] {
            let fields = key.insert_fields(backend).unwrap();
            assert_eq!(
                fields,
                doc! {
                    "document_schema_version": 1_i64,
                    "sandbox_id": "sbx_fixture",
                    "generation": 7_i64,
                    "deployment": "fixture",
                    "backend": serialized
                }
            );
            assert_eq!(read_backend(&fields).unwrap(), backend);
        }
    }

    #[test]
    fn route_key_stays_readable_when_generation_cannot_be_inserted() {
        let key = RouteKey::new("fixture", "sbx_fixture", u64::MAX).unwrap();
        assert!(key.filter().get_str("_id").is_ok());
        assert!(matches!(
            key.insert_fields(Backend::Opensandbox),
            Err(AdapterError::Rejected(_))
        ));
    }
}
