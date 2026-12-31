use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::os::unix::fs::FileExt as _;

use cma_runtime::desktop_transport_plan::{
    descriptor_endpoint, listener_descriptor, token_map_effects, token_map_flags, token_map_record,
    TokenMapEffect,
};

// formal: core — Create and transfer the exact successful memory file descriptor. | desktop_transport_plan::listener_descriptor
pub(in crate::desktop_process) fn create() -> io::Result<File> {
    // memfd_create(2) defines these flags for close-on-exec and seal support.
    let flags = token_map_flags(libc::MFD_CLOEXEC, libc::MFD_ALLOW_SEALING);
    let observed = unsafe { libc::memfd_create(c"cma-desktop-token".as_ptr(), flags) };
    let fd = listener_descriptor(observed).ok_or_else(io::Error::last_os_error)?;
    Ok(unsafe { File::from_raw_fd(fd) })
}

// formal: core — Write the original record and apply the ordered seal effects. | desktop_transport_plan::token_map_effects
pub(super) fn seal(file: &File, token: &str, destination: &str) -> io::Result<()> {
    let record = token_map_record(token, destination);
    let mapping = format!(
        "{}{}{}{}",
        record.token, record.separator, record.destination, record.end
    );
    // F_ADD_SEALS(2const) lists the four write, size change and seal locks.
    let effects = token_map_effects(
        libc::F_SEAL_WRITE,
        libc::F_SEAL_GROW,
        libc::F_SEAL_SHRINK,
        libc::F_SEAL_SEAL,
    );
    for effect in effects {
        match effect {
            TokenMapEffect::Resize(size) => file.set_len(size)?,
            TokenMapEffect::WriteAt(offset) => file.write_all_at(mapping.as_bytes(), offset)?,
            TokenMapEffect::Seal(seals) => {
                let observed = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) };
                listener_descriptor(observed).ok_or_else(io::Error::last_os_error)?;
            }
        }
    }
    Ok(())
}

// formal: core — Render the exact process and retained descriptor endpoint. | desktop_transport_plan::descriptor_endpoint
pub(in crate::desktop_process) fn endpoint(file: &File) -> String {
    let endpoint = descriptor_endpoint(std::process::id(), file.as_raw_fd());
    format!(
        "{}{}{}{}",
        endpoint.prefix, endpoint.process, endpoint.separator, endpoint.descriptor
    )
}
