use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

const REQUIRED_INPUTS: [&str; 4] = [
    "manifest.json",
    "samples.jsonl",
    "faults.jsonl",
    "reconcile.jsonl",
];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    Malformed,
    DigestMismatch,
    Io(io::ErrorKind),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::InvalidData {
            Self::Malformed
        } else {
            Self::Io(error.kind())
        }
    }
}

pub(super) fn verify(directory: &Path) -> Result<(), Error> {
    let root = directory.canonicalize()?;
    let index = bundle_file(&root, "checksums.txt")?;
    let mut names = BTreeSet::new();
    let mut paths = BTreeSet::from([index.clone()]);
    let mut missing = false;
    let mut mismatched = false;

    for line in BufReader::new(File::open(index)?).lines() {
        let line = line?;
        let (digest, name) = parse(&line)?;
        if !names.insert(name.to_owned()) {
            return Err(Error::Malformed);
        }
        let path = match bundle_file(&root, name) {
            Ok(path) => path,
            Err(Error::Io(io::ErrorKind::NotFound)) => {
                missing = true;
                continue;
            }
            Err(error) => return Err(error),
        };
        if !paths.insert(path.clone()) {
            return Err(Error::Malformed);
        }
        mismatched |= hash_file(&path)? != digest;
    }

    if mismatched {
        return Err(Error::DigestMismatch);
    }
    if missing || REQUIRED_INPUTS.iter().any(|path| !names.contains(*path)) {
        return Err(Error::Io(io::ErrorKind::NotFound));
    }
    Ok(())
}

fn parse(line: &str) -> Result<(&str, &str), Error> {
    let (digest, rest) = line.split_once(' ').ok_or(Error::Malformed)?;
    let name = rest.strip_prefix([' ', '*']).ok_or(Error::Malformed)?;
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Error::Malformed);
    }
    Ok((digest, name))
}

pub(super) fn bundle_file(root: &Path, name: &str) -> Result<PathBuf, Error> {
    if name.len() > 256
        || !name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
        || name
            .split('/')
            .any(|segment| matches!(segment, "" | "." | ".."))
    {
        return Err(Error::Malformed);
    }
    let path = root.join(name).canonicalize()?;
    if !path.starts_with(root) || !fs::metadata(&path)?.is_file() {
        return Err(Error::Malformed);
    }
    Ok(path)
}

fn hash_file(path: &Path) -> io::Result<String> {
    let mut sha = Sha256::new();
    io::copy(&mut File::open(path)?, &mut sha)?;
    Ok(format!("{:x}", sha.finalize()))
}

pub(super) fn write(directory: &Path) -> Result<(), Error> {
    let root = directory.canonicalize()?;
    let index = root.join("checksums.txt");
    let mut files = Vec::new();
    collect_files(&root, &mut files)?;
    files.sort_unstable();
    let pending = root.join(format!(".checksums-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&pending)?;
        for file in files {
            if file == index {
                continue;
            }
            let path = file.strip_prefix(&root).map_err(|_| Error::Malformed)?;
            let path = path.to_str().ok_or(Error::Malformed)?;
            bundle_file(&root, path)?;
            writeln!(output, "{}  {path}", hash_file(&file)?)?;
        }
        output.sync_all()?;
        fs::rename(&pending, index)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result
}

fn collect_files(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), Error> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_files(&entry.path(), files)?;
        } else if kind.is_file() {
            files.push(entry.path());
        } else {
            return Err(Error::Malformed);
        }
    }
    Ok(())
}
