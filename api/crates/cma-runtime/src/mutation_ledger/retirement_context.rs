//! Exact singleton context for a source inventory, not restore authority.
use super::{field, invalid, Connection, Result, RuntimeConfig, Sha256};
use cma_runtime::indexed_deactivation_rules::InventoryContext;
use cma_runtime::ledger_format_checks::{ledger_admission, ledger_owner, ledger_root};
use cma_runtime::retirement_intake::{
    active_revision, inventory_counts, inventory_geometry, inventory_header, inventory_key_width,
    inventory_width,
};
use sha2::Digest;

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Context {
    pub(super) store: Vec<u8>,
    pub(super) generation: Vec<u8>,
    sandbox: String,
    home_identity: String,
    roots: [String; 3],
    admission: String,
    // revision, reserved, operations, authority, terminal, in schema order.
    pub(super) accounting: [i64; 5],
    // page_size, page_count, freelist_count, max_page_count.
    pub(super) geometry: [i64; 4],
}

impl Context {
    // formal: no decision — Borrow each retained Context field in stored coordinate order.
    pub(crate) fn observed_fields(&self) -> InventoryContext<'_> {
        InventoryContext {
            store: self.store.as_slice(),
            generation: self.generation.as_slice(),
            sandbox: self.sandbox.as_bytes(),
            home: self.home_identity.as_bytes(),
            roots: [
                self.roots[0].as_bytes(), self.roots[1].as_bytes(), self.roots[2].as_bytes(),
            ],
            admission: self.admission.as_bytes(),
            accounting: &self.accounting,
            geometry: &self.geometry,
        }
    }

    // formal: core — Read a positive revision from the signed accounting value. | retirement_intake::active_revision
    pub(crate) fn revision(&self) -> Result<u64> {
        let revision = self.accounting[0];
        if !active_revision(revision) {
            return Err(invalid());
        }
        u64::try_from(revision).map_err(|_| invalid())
    }

    // formal: core — Bound metadata before reading the inventory and validate the decoded context and schema. | retirement_intake::inventory_width
    pub(super) fn read(db: &Connection, config: &RuntimeConfig) -> Result<Self> {
        let bytes: i64 = db
            .query_row(
                "SELECT length(store_id)+length(generation)+length(CAST(sandbox AS BLOB))+
             length(CAST(home AS BLOB))+length(CAST(state_root AS BLOB))+
             length(CAST(home_root AS BLOB))+length(CAST(transfer_root AS BLOB))+
             length(CAST(admission AS BLOB)) FROM metadata WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .map_err(|_| invalid())?;
        if !inventory_width(bytes) {
            return Err(invalid());
        }
        let mut context = db
            .query_row(
                "SELECT store_id,generation,sandbox,home,state_root,home_root,transfer_root,
             admission,revision,reserved,operations,authority,terminal
             FROM metadata,accounting WHERE metadata.singleton=1 AND accounting.singleton=1",
                [],
                |r| {
                    Ok(Self {
                        store: r.get(0)?,
                        generation: r.get(1)?,
                        sandbox: r.get(2)?,
                        home_identity: r.get(3)?,
                        roots: [r.get(4)?, r.get(5)?, r.get(6)?],
                        admission: r.get(7)?,
                        accounting: [r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?],
                        geometry: [0; 4],
                    })
                },
            )
            .map_err(|_| invalid())?;
        for (index, name) in [
            "page_size",
            "page_count",
            "freelist_count",
            "max_page_count",
        ]
        .into_iter()
        .enumerate()
        {
            context.geometry[index] = db
                .pragma_query_value(None, name, |r| r.get(0))
                .map_err(|_| invalid())?;
        }
        crate::mutation_ledger::schema::verify_historical(db)?;
        context.validate(config)?;
        Ok(context)
    }

    // formal: core — Validate the generation, account identity, normalized roots, accounting and page geometry. | retirement_intake::inventory_geometry
    pub(crate) fn validate(&self, config: &RuntimeConfig) -> Result<()> {
        if !inventory_header(
            self.store.len(),
            super::fence::decode(&self.generation)?,
            config.generation,
        ) || !ledger_owner(
            &self.sandbox,
            &self.home_identity,
            &config.sandbox_id,
            config.home_identity.as_deref(),
        ) || !ledger_admission(&self.admission)
        {
            return Err(invalid());
        }
        for (raw, expected) in self
            .roots
            .iter()
            .zip([&config.state_root, &config.home, &config.checkpoint_root])
        {
            if !inventory_key_width(raw.len())
                || !ledger_root(
                    &crate::paths::path_parts(std::path::Path::new(raw)),
                    &crate::paths::path_parts(expected),
                )
            {
                return Err(invalid());
            }
        }
        if !inventory_counts(self.accounting) || !inventory_geometry(self.geometry) {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn bytes(&self) -> usize {
        self.store.len()
            + self.generation.len()
            + self.sandbox.len()
            + self.home_identity.len()
            + self.roots.iter().map(String::len).sum::<usize>()
            + self.admission.len()
            + 9 * 8
    }

    pub(crate) fn hash_into(&self, digest: &mut Sha256) {
        digest.update(b"cma-v2-retirement-inventory-context-v1\0");
        for value in [
            self.store.as_slice(),
            &self.generation,
            self.sandbox.as_bytes(),
            self.home_identity.as_bytes(),
            self.roots[0].as_bytes(),
            self.roots[1].as_bytes(),
            self.roots[2].as_bytes(),
            self.admission.as_bytes(),
        ] {
            field(digest, Some(value));
        }
        for value in self.accounting.iter().chain(&self.geometry) {
            digest.update(value.to_be_bytes());
        }
    }
}
