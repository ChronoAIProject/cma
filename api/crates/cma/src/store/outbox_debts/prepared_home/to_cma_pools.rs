//! Definitions that move to `cma-pools`.

use super::*;

pub(crate) fn prepared_home_from_doc(row: &Document) -> Option<SandboxHome> {
    let home = row
        .get_document("record")
        .ok()?
        .get_document("payload")
        .ok()?
        .get_document("home")
        .ok()?;
    mongodb::bson::deserialize_from_document(home.clone()).ok()
}
