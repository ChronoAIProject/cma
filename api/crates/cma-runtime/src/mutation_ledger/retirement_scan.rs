//! One bounded, consistent audit includes unselected rows and shared processes.
use cma_runtime::retirement_guard::{charge_source, classify_group, GroupRelation, ReadLimit};
use cma_runtime::retirement_walk::{following_table, scan_time};
use rusqlite::Connection;
use sha2::Digest;

use super::selection::Selection;
use super::{
    accounting::Audit, invalid, page, Auxiliary, Context, Kind, Result, RuntimeConfig, Sha256,
    SourceRow, BYTES,
};

pub(super) fn group(
    db: &Connection,
    config: &RuntimeConfig,
    context: &Context,
    selection: &Selection,
) -> Result<(u64, String)> {
    let mut audit = Audit::default();
    let mut kind = Kind::Operations;
    let mut after = (Vec::new(), String::new());
    let mut scanned = 0_u64;
    let mut bytes = 0_usize;
    let mut selected = 0;
    let mut digest = Sha256::new();
    let start = std::time::Instant::now();
    loop {
        if !scan_time(start.elapsed().as_nanos()) {
            return Err(invalid());
        }
        let (rows, more) = page(db, config, kind, &after, BYTES - context.bytes())?;
        for row in &rows {
            scanned += 1;
            bytes =
                charge_source(ReadLimit::Scan, scanned, bytes, row.bytes()).ok_or_else(invalid)?;
            audit.observe(db, row)?;
            if let SourceRow::Auxiliary(Auxiliary::Process { cwd, .. }) = row {
                // Valid process paths may spell the same Worktree differently.
                // Compare parsed identity without requiring the path to exist.
                let worktree = crate::worktree::parse_path(&config.home, std::path::Path::new(cwd))
                    .ok_or_else(invalid)?;
                if selection.worktrees.contains(&worktree) {
                    return Err(invalid());
                }
            }
            if classify_group(row.group()?.as_deref(), &selection.proof.key)
                == GroupRelation::Selected
            {
                row.hash_into(&mut digest);
                selected += 1;
            }
        }
        if more {
            let (scope, key) = rows.last().ok_or_else(invalid)?.key();
            after = (scope.into(), key.into());
        } else {
            audit.end_table(db, kind)?;
            let Some(next) = following_table(kind) else {
                break;
            };
            kind = next;
            after = (Vec::new(), String::new());
        }
    }
    audit.finish(context)?;
    Ok((selected, format!("{:x}", digest.finalize())))
}
