//! Definitions that move to `cma-api-rest`.

use super::*;

pub(in super::super) fn small_file_read(uri: &Uri) -> Option<(AgentFileQuery, usize)> {
    let Query(query) = Query::<AgentFileQuery>::try_from_uri(uri).ok()?;
    if !query.is_preview() || !layer3_adapter::valid_agent_file_path(&query.path) {
        return None;
    }
    // JSON may escape every path byte as six characters. The fixed fields,
    // digest and size fit in 512 bytes. Charge Base64 only up to the request.
    let limit = 6 * 1024 + 512 + (query.max_bytes? as usize).div_ceil(3) * 4;
    Some((query, limit))
}
