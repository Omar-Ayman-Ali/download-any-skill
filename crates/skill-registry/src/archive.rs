use std::io::{self, Cursor, Read};

use flate2::read::GzDecoder;
use skill_types::{PackageFile, Result, SkillError, SkillPackage};
use tar::{Archive, EntryType};
use zip::ZipArchive;

use crate::http::{MAX_FILE_BYTES, MAX_FILES, MAX_TOTAL_BYTES, normalize_root_skill_md};

const MAX_TAR_STREAM_BYTES: u64 = MAX_TOTAL_BYTES + 16 * 1024 * 1024;
const MAX_SCAN_ENTRIES: usize = MAX_FILES + 64;

struct CappedReader<R> {
    inner: R,
    limit: u64,
    read: u64,
}

impl<R: Read> Read for CappedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.limit.saturating_sub(self.read);
        if remaining == 0 {
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? > 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "archive exceeds size limit",
                ));
            }
            return Ok(0);
        }
        let max = buf.len().min(remaining as usize);
        let n = self.inner.read(&mut buf[..max])?;
        self.read = self.read.saturating_add(n as u64);
        Ok(n)
    }
}

pub(crate) fn extract_archive(
    bytes: &[u8],
    skip_entry: impl Fn(&str) -> bool,
) -> Result<SkillPackage> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        extract_tar_gz(bytes, skip_entry)
    } else if bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
    {
        extract_zip(bytes, skip_entry)
    } else {
        Err(SkillError::Other(
            "The downloaded skill archive format is not supported.".into(),
        ))
    }
}

pub(crate) fn extract_zip(
    zip_bytes: &[u8],
    skip_entry: impl Fn(&str) -> bool,
) -> Result<SkillPackage> {
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes)).map_err(|_| {
        SkillError::Other("The downloaded skill archive could not be opened.".into())
    })?;

    let entry_count = archive.len();
    if entry_count > MAX_SCAN_ENTRIES {
        return Err(SkillError::Unsafe(format!(
            "This skill has more than {MAX_FILES} files."
        )));
    }

    let mut raw_entries: Vec<(usize, String, bool)> = Vec::new();
    let mut complete = true;

    for idx in 0..entry_count {
        let entry = archive.by_index(idx).map_err(|_| {
            SkillError::Other("Could not read a file from the skill archive.".into())
        })?;
        if entry.is_dir() {
            continue;
        }
        if let Some(mode) = entry.unix_mode()
            && (mode & 0o170000) != 0
            && (mode & 0o170000) != 0o100000
        {
            complete = false;
            continue;
        }
        let raw_name = entry.name().map_err(|_| {
            SkillError::Other("Could not read a file name from the skill archive.".into())
        })?;
        let name = strip_dot_slash(&raw_name).to_owned();
        if skip_entry(&name) {
            continue;
        }
        let executable = entry.unix_mode().is_some_and(|m| m & 0o111 != 0);
        raw_entries.push((idx, name, executable));
    }

    let strip_prefix = common_top_folder(raw_entries.iter().map(|(_, name, _)| name.as_str()));

    let mut keep: Vec<(usize, String, bool)> = Vec::with_capacity(raw_entries.len());
    for (idx, name, executable) in raw_entries {
        let path = strip_prefix
            .as_deref()
            .and_then(|p| name.strip_prefix(p))
            .unwrap_or(&name)
            .to_owned();
        if path.is_empty() || skip_entry(&path) {
            continue;
        }
        keep.push((idx, path, executable));
    }

    if keep.len() > MAX_FILES {
        return Err(SkillError::Unsafe(format!(
            "This skill has more than {MAX_FILES} files."
        )));
    }

    let mut files = Vec::with_capacity(keep.len());
    let mut total: u64 = 0;

    for (idx, path, executable) in keep {
        let entry = archive.by_index(idx).map_err(|_| {
            SkillError::Other("Could not read a file from the skill archive.".into())
        })?;
        let bytes = read_entry_capped(entry, &mut total)?;
        files.push(PackageFile {
            path,
            bytes,
            executable,
        });
    }

    Ok(finalize_package(files, complete))
}

pub(crate) fn extract_tar_gz(
    gz_bytes: &[u8],
    skip_entry: impl Fn(&str) -> bool,
) -> Result<SkillPackage> {
    let decoder = GzDecoder::new(Cursor::new(gz_bytes));
    let capped = CappedReader {
        inner: decoder,
        limit: MAX_TAR_STREAM_BYTES,
        read: 0,
    };
    let mut archive = Archive::new(capped);

    let entries = archive.entries().map_err(|_| {
        SkillError::Other("The downloaded skill archive could not be opened.".into())
    })?;

    let mut raw_files: Vec<PackageFile> = Vec::new();
    let mut scanned = 0usize;
    let mut total: u64 = 0;
    let mut complete = true;

    for entry_res in entries {
        scanned += 1;
        if scanned > MAX_SCAN_ENTRIES {
            return Err(SkillError::Unsafe(format!(
                "This skill has more than {MAX_FILES} files."
            )));
        }

        let entry = entry_res.map_err(|err| {
            if err.kind() == io::ErrorKind::InvalidData {
                SkillError::Unsafe("This skill exceeds the 60 MB total size limit.".into())
            } else {
                SkillError::Other("Could not read a file from the skill archive.".into())
            }
        })?;

        match entry.header().entry_type() {
            EntryType::Directory => continue,
            EntryType::Regular => {}
            _ => {
                complete = false;
                continue;
            }
        }

        let path = entry.path().map_err(|_| {
            SkillError::Other("Could not read a file name from the skill archive.".into())
        })?;
        let raw_name = path.to_str().ok_or_else(|| {
            SkillError::Unsafe("The archive contains an invalid file path.".into())
        })?;
        let name = strip_dot_slash(raw_name).to_owned();
        if name.is_empty() || skip_entry(&name) {
            continue;
        }
        let executable = entry.header().mode().is_ok_and(|m| m & 0o111 != 0);
        let bytes = read_entry_capped(entry, &mut total)?;
        raw_files.push(PackageFile {
            path: name,
            bytes,
            executable,
        });
    }

    let strip_prefix = common_top_folder(raw_files.iter().map(|f| f.path.as_str()));
    let mut files = Vec::with_capacity(raw_files.len());
    for mut file in raw_files {
        if let Some(ref prefix) = strip_prefix
            && let Some(stripped) = file.path.strip_prefix(prefix.as_str())
        {
            file.path = stripped.to_owned();
        }
        if file.path.is_empty() || skip_entry(&file.path) {
            continue;
        }
        files.push(file);
    }

    if files.len() > MAX_FILES {
        return Err(SkillError::Unsafe(format!(
            "This skill has more than {MAX_FILES} files."
        )));
    }

    Ok(finalize_package(files, complete))
}

fn read_entry_capped(reader: impl Read, total: &mut u64) -> Result<Vec<u8>> {
    let remaining = MAX_TOTAL_BYTES.saturating_sub(*total);
    let limit = MAX_FILE_BYTES.min(remaining);
    let mut buf = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|err| {
            if err.kind() == io::ErrorKind::InvalidData {
                SkillError::Unsafe("This skill exceeds the 60 MB total size limit.".into())
            } else {
                SkillError::Other("Could not extract a file from the skill archive.".into())
            }
        })?;
    if buf.len() as u64 > MAX_FILE_BYTES {
        return Err(SkillError::Unsafe(
            "A file in this skill exceeds the 25 MB limit.".into(),
        ));
    }
    *total = total.saturating_add(buf.len() as u64);
    if *total > MAX_TOTAL_BYTES {
        return Err(SkillError::Unsafe(
            "This skill exceeds the 60 MB total size limit.".into(),
        ));
    }
    Ok(buf)
}

fn finalize_package(mut files: Vec<PackageFile>, complete: bool) -> SkillPackage {
    normalize_root_skill_md(&mut files, |f| f.path.as_str(), |f, p| f.path = p);
    SkillPackage { files, complete }
}

fn strip_dot_slash(mut name: &str) -> &str {
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    name
}

fn common_top_folder<'a>(mut names: impl Iterator<Item = &'a str>) -> Option<String> {
    let first = names.next()?;
    let (top, _) = first.split_once('/')?;
    if top.is_empty() {
        return None;
    }
    let prefix = format!("{top}/");
    if names.all(|name| name.starts_with(&prefix)) {
        Some(prefix)
    } else {
        None
    }
}
