use super::*;
use crate::store::{transaction_scope as tx, usage_reports::ReportingStore};
use cma_usage::usage_export::measured::bridge::{bridge_binds_parent, prepare_bridge_write};
use layer2_core::{
    sandbox::Sandbox,
    sandbox_metrics::{Binding, MetricsError},
};

pub(crate) async fn retain_binding_bridge(
    store: &ReportingStore,
    session: &mut ClientSession,
    binding: &Binding,
    parent: &Sandbox,
    at: u64,
) -> tx::Result<()> {
    let resource = super::super::records::resource_snapshot(parent);
    if !bridge_binds_parent(
        binding,
        parent.id.as_str(),
        parent.owner.as_str(),
        &resource,
    ) {
        return Err(tx::domain(MetricsError::Unavailable));
    }
    let prefix = keys::bridge(&binding.id);
    let row = store
        .collection(INVENTORY)
        .find_one(keys::page(&prefix, None).map_err(|_| tx::domain(MetricsError::Unavailable))?)
        .sort(doc! {"_id":-1})
        .session(&mut *session)
        .await
        .map_err(tx::mongo)?;
    let previous = row
        .as_ref()
        .map(decode::<BindingProof>)
        .transpose()
        .map_err(|_| tx::domain(MetricsError::Unavailable))?;
    let write = prepare_bridge_write(binding, resource, at, previous.as_ref())
        .map_err(|_| tx::domain(MetricsError::Unavailable))?;
    store
        .collection(INVENTORY)
        .replace_one(doc! {"_id":write.id}, write.row)
        .upsert(true)
        .session(session)
        .await
        .map_err(tx::mongo)?;
    Ok(())
}
