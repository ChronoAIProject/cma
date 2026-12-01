use std::{io, path::Path};

mod catalog;
mod checksums;
#[cfg(test)]
mod tests;

pub(super) use catalog::{row, Row};

pub(super) enum Scope {
    All,
    Row(&'static Row),
}

pub(super) fn plan(lane: &Path, scope: Scope, evidence: &Path) -> Result<(), &'static str> {
    if !lane.is_file() || evidence.as_os_str().is_empty() {
        return Err("qualification requires a lane file and evidence directory");
    }
    if evidence.exists() && !evidence.is_dir() {
        return Err("qualification evidence path must be a directory");
    }
    let rows = match scope {
        Scope::All => catalog::ROWS.as_slice(),
        Scope::Row(ref row) => std::slice::from_ref(row),
    };
    if !rows.iter().all(|row| row.valid()) {
        return Err("invalid qualification catalog");
    }
    tracing::info!(
        rows = rows.len(),
        minimum_cases = rows.iter().map(|row| row.minimum_cases()).sum::<usize>(),
        "computed qualification coverage"
    );
    Err("qualification execution requires the composed scenario runners")
}

pub(super) fn verify(directory: &Path) -> Result<(), &'static str> {
    match checksums::verify(directory) {
        Ok(()) => Err("qualification acceptance requires the composed evidence validators"),
        Err(checksums::Error::Malformed) => Err("qualification evidence checksum index is invalid"),
        Err(checksums::Error::DigestMismatch) => Err("qualification evidence checksum mismatch"),
        Err(checksums::Error::Io(kind)) if kind == io::ErrorKind::NotFound => {
            Err("qualification evidence bundle is incomplete")
        }
        Err(checksums::Error::Io(_)) => Err("cannot read qualification evidence bundle"),
    }
}
