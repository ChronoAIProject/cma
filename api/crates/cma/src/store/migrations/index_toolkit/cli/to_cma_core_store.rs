//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) fn parse(arguments: &[String]) -> Result<Operation> {
    let args = arguments.iter().map(String::as_str).collect::<Vec<_>>();
    match args.as_slice() {
        ["--index-catalog"] => Ok(Operation::Catalog),
        ["--index-preflight", names] => Ok(Operation::Preflight(catalog::select(names)?)),
        ["--activity-index-size"] => Ok(Operation::Inspect {
            queries: vec![catalog::activity()],
            verify: false,
            legacy: true,
        }),
        [mode @ ("--index-size" | "--index-verify"), names] => Ok(Operation::Inspect {
            queries: catalog::select(names)?,
            verify: *mode == "--index-verify",
            legacy: false,
        }),
        ["--index-status", name] => Ok(Operation::Status(catalog::one(name)?)),
        ["--activity-index-build", checksum, image] => {
            build("activity-first-page", checksum, image, "1800")
        }
        ["--activity-index-build", checksum, image, timeout] => {
            build("activity-first-page", checksum, image, timeout)
        }
        ["--index-build", name, checksum, image] => build(name, checksum, image, "1800"),
        ["--index-build", name, checksum, image, timeout] => build(name, checksum, image, timeout),
        ["--index-abort", name, checksum, image, fence] => {
            let fence = fence
                .parse::<i64>()
                .map_err(|_| "abort requires the previous attempt fence")?;
            if fence < 1 || fence == i64::MAX {
                return Err("abort fence is outside bounds");
            }
            Ok(Operation::Abort {
                query: catalog::one(name)?,
                checksum: (*checksum).into(),
                image: (*image).into(),
                fence,
            })
        }
        _ => Err("unsupported named-query index command or arguments"),
    }
}

pub(super) fn build(name: &str, checksum: &str, image: &str, timeout: &str) -> Result<Operation> {
    let timeout = timeout
        .parse::<u64>()
        .map_err(|_| "index timeout must be an integer")?;
    if !(60..=1800).contains(&timeout) {
        return Err("index timeout must be between 60 and 1800 seconds");
    }
    Ok(Operation::Build {
        query: catalog::one(name)?,
        checksum: checksum.into(),
        image: image.into(),
        timeout,
    })
}
