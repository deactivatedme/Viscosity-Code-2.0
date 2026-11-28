#![forbid(unsafe_code)]

mod copy;
mod text;
mod watcher;

use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::BTreeSet,
    fs::{self, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};
pub use text::decode;
use vc_protocol::{
    DirEntry, FileKind, ReadBinaryResult, ReadFileResult, RpcError, WriteBinaryParams,
    WriteFileParams, WriteFileResult,
};
pub use watcher::Watcher;

const MAX_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct PathPolicy {
    roots: BTreeSet<PathBuf>,
}

impl PathPolicy {
    pub fn add_root(&mut self, path: impl AsRef<Path>) -> Result<PathBuf, RpcError> {
        self.add_root_with(path.as_ref(), |root| Ok(root.to_owned()))
    }

    pub fn remove_root(&mut self, canonical_root: &Path) {
        self.roots.remove(canonical_root);
    }

    pub fn add_root_with<T>(
        &mut self,
        path: &Path,
        validate: impl FnOnce(&Path) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let root = canonical_directory(path)?;
        let result = validate(&root)?;
        self.roots.insert(root);
        Ok(result)
    }

    pub fn resolve(&self, path: impl AsRef<Path>) -> Result<PathBuf, RpcError> {
        let path = path.as_ref();
        let outside = || {
            RpcError::path_outside_workspace(format!(
                "Path is outside a registered workspace: {}",
                path.display()
            ))
        };
        if !path.is_absolute() || self.roots.is_empty() || !valid_path_components(path) {
            return Err(outside());
        }
        for ancestor in path.ancestors() {
            match fs::symlink_metadata(ancestor) {
                Ok(_) => {
                    let remainder = path.strip_prefix(ancestor).map_err(|_| outside())?;
                    let canonical = vc_platform::canonicalize(ancestor).map_err(|error| {
                        if error.kind() == ErrorKind::NotFound {
                            outside()
                        } else {
                            error.into()
                        }
                    })?;
                    let resolved = if remainder.as_os_str().is_empty() {
                        canonical
                    } else {
                        canonical.join(vc_platform::native_path(remainder))
                    };
                    return self
                        .roots
                        .iter()
                        .any(|root| resolved.starts_with(root))
                        .then_some(resolved)
                        .ok_or_else(outside);
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(outside())
    }

    fn resolve_entry(&self, path: &Path) -> Result<PathBuf, RpcError> {
        let resolved = self.resolve(path)?;
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            let entry = vc_platform::canonicalize(parent).map(|parent| parent.join(name));
            if let Ok(entry) = entry
                && self.roots.iter().any(|root| entry.starts_with(root))
            {
                return Ok(entry);
            }
            if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink()) {
                return Err(RpcError::path_outside_workspace(
                    "Symlink entry is outside the workspace",
                ));
            }
        }
        Ok(resolved)
    }

    pub fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>, RpcError> {
        let path = self.resolve(path)?;
        let mut entries = fs::read_dir(path)?
            .map(|entry| {
                let entry = entry?;
                describe(&entry.path(), entry.metadata()?)
            })
            .collect::<Result<Vec<_>, RpcError>>()?;
        entries.sort_by_cached_key(|entry| {
            (
                entry.kind != FileKind::Dir,
                entry.name.to_lowercase(),
                entry.name.clone(),
            )
        });
        Ok(entries)
    }

    pub fn stat(&self, path: &Path) -> Result<DirEntry, RpcError> {
        let path = self.resolve_entry(path)?;
        describe(&path, fs::symlink_metadata(&path)?)
    }

    pub fn read_file(
        &self,
        path: &Path,
        max_bytes: Option<u64>,
        encoding: Option<&str>,
    ) -> Result<ReadFileResult, RpcError> {
        let (bytes, metadata) = self.read_bytes(path, max_bytes)?;
        let (content, encoding, has_bom) = text::decode(&bytes, encoding)?;
        let line_ending = text::line_ending(&content);
        Ok(ReadFileResult {
            content,
            encoding,
            has_bom,
            line_ending,
            mtime_ms: mtime(&metadata)?,
            size: bytes.len() as u64,
            hash: text::hash(&bytes),
        })
    }

    pub fn read_binary(
        &self,
        path: &Path,
        max_bytes: Option<u64>,
    ) -> Result<ReadBinaryResult, RpcError> {
        let (bytes, metadata) = self.read_bytes(path, max_bytes)?;
        Ok(ReadBinaryResult {
            data_base64: STANDARD.encode(&bytes),
            size: bytes.len() as u64,
            mtime_ms: mtime(&metadata)?,
        })
    }

    fn read_bytes(
        &self,
        path: &Path,
        max_bytes: Option<u64>,
    ) -> Result<(Vec<u8>, Metadata), RpcError> {
        let path = self.resolve(path)?;
        if !fs::metadata(&path)?.is_file() {
            return Err(RpcError::unsupported("Path is not a regular file"));
        }
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        let max_bytes = max_bytes.unwrap_or(MAX_BYTES);
        if metadata.len() > max_bytes {
            return Err(too_large(metadata.len()));
        }
        let mut bytes = Vec::new();
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max_bytes {
            return Err(too_large(bytes.len() as u64));
        }
        Ok((bytes, metadata))
    }

    pub fn write_file(&self, params: WriteFileParams) -> Result<WriteFileResult, RpcError> {
        let path = self.resolve(&params.path)?;
        let bytes = text::encode(
            &params.content,
            params.encoding.as_deref().unwrap_or("utf-8"),
            params.has_bom.unwrap_or(false),
        )?;
        let metadata = match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => Some(metadata),
            Ok(_) => return Err(RpcError::unsupported("Path is not a regular file")),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if metadata.is_some()
            && !params.force.unwrap_or(false)
            && let Some(expected) = params.expected_hash.as_deref()
        {
            let disk_hash = text::hash_reader(File::open(&path)?)?;
            if disk_hash != expected {
                return Err(RpcError::conflict("File changed on disk")
                    .with_details(serde_json::json!({ "diskHash": disk_hash })));
            }
        }

        Self::persist_bytes(&path, &bytes, metadata, true)
    }

    pub fn write_binary(&self, params: WriteBinaryParams) -> Result<WriteFileResult, RpcError> {
        const LIMIT: usize = 64 * 1024 * 1024;
        if params.data_base64.len() > LIMIT.div_ceil(3) * 4 {
            return Err(too_large((params.data_base64.len() / 4 * 3) as u64));
        }
        let bytes = STANDARD
            .decode(params.data_base64)
            .map_err(|_| RpcError::invalid_params("Invalid base64 binary data"))?;
        if bytes.len() > LIMIT {
            return Err(too_large(bytes.len() as u64));
        }
        let path = self.resolve(&params.path)?;
        let metadata = match fs::metadata(&path) {
            Ok(_) if !params.overwrite => {
                return Err(RpcError::already_exists("File already exists"));
            }
            Ok(metadata) if metadata.is_file() => Some(metadata),
            Ok(_) => return Err(RpcError::unsupported("Path is not a regular file")),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        Self::persist_bytes(&path, &bytes, metadata, params.overwrite)
    }

    /// Restore exact bytes without the interactive binary RPC size limit.
    pub fn restore_regular_file(
        &self,
        path: &Path,
        bytes: &[u8],
        executable: bool,
    ) -> Result<(), RpcError> {
        let entry = self.resolve_entry(path)?;
        let metadata = match fs::symlink_metadata(&entry) {
            Ok(metadata) if metadata.is_file() => Some(metadata),
            Ok(_) => return Err(RpcError::conflict("Target is not a regular file")),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let parent = entry
            .parent()
            .ok_or_else(|| RpcError::invalid_params("Missing file parent"))?;
        fs::create_dir_all(parent)?;
        let mode = tempfile::Builder::new();
        #[cfg(unix)]
        let mut mode = mode;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            mode.permissions(fs::Permissions::from_mode(if executable {
                0o777
            } else {
                0o666
            }));
        }
        #[cfg(not(unix))]
        let _ = executable;
        let mut file = mode.tempfile_in(parent)?;
        file.write_all(bytes)?;
        #[cfg(unix)]
        if let Some(previous) = metadata {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = previous.permissions();
            let original = permissions.mode();
            permissions.set_mode(if executable {
                original | 0o100
            } else {
                original & !0o111
            });
            file.as_file().set_permissions(permissions)?;
        }
        #[cfg(not(unix))]
        let _ = metadata;
        file.as_file().sync_all()?;
        file.persist(entry).map_err(persist_error)?;
        Ok(())
    }

    fn persist_bytes(
        path: &Path,
        bytes: &[u8],
        metadata: Option<Metadata>,
        overwrite: bool,
    ) -> Result<WriteFileResult, RpcError> {
        let parent = path
            .parent()
            .ok_or_else(|| RpcError::invalid_params("File must have a parent directory"))?;
        let builder = tempfile::Builder::new();
        #[cfg(unix)]
        let mut builder = builder;
        #[cfg(not(unix))]
        let _ = metadata;
        #[cfg(unix)]
        if metadata.is_none() {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let mut temp = builder.tempfile_in(parent)?;
        temp.write_all(bytes)?;
        #[cfg(unix)]
        if let Some(metadata) = metadata {
            temp.as_file().set_permissions(metadata.permissions())?;
        }
        temp.as_file().sync_all()?;
        let persisted = if overwrite {
            temp.persist(path)
        } else {
            temp.persist_noclobber(path)
        };
        let file = persisted.map_err(|error| {
            if !overwrite && error.error.kind() == ErrorKind::AlreadyExists {
                RpcError::already_exists("File already exists")
            } else {
                persist_error(error)
            }
        })?;
        Ok(WriteFileResult {
            mtime_ms: mtime(&file.metadata()?)?,
            size: bytes.len() as u64,
            hash: text::hash(bytes),
        })
    }

    pub fn create_file(&self, path: &Path) -> Result<(), RpcError> {
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(self.resolve(path)?)?;
        Ok(())
    }

    pub fn create_dir(&self, path: &Path) -> Result<(), RpcError> {
        let path = self.resolve(path)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        Ok(fs::create_dir(path)?)
    }

    fn protect_root(&self, path: &Path) -> Result<(), RpcError> {
        if self.roots.contains(path) {
            return Err(RpcError::permission_denied(
                "Cannot delete or rename the workspace root",
            ));
        }
        Ok(())
    }

    pub fn rename(&self, from: &Path, to: &Path) -> Result<(), RpcError> {
        let from = self.resolve_entry(from)?;
        self.protect_root(&from)?;
        let to = self.resolve_entry(to)?;
        self.protect_root(&to)?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        match rustix::fs::renameat_with(
            rustix::fs::CWD,
            &from,
            rustix::fs::CWD,
            &to,
            rustix::fs::RenameFlags::NOREPLACE,
        ) {
            Ok(()) => return Ok(()),
            Err(
                rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS | rustix::io::Errno::NOTSUP,
            ) => {}
            Err(error) => return Err(std::io::Error::from(error).into()),
        }
        match fs::symlink_metadata(&to) {
            Ok(_) => return Err(RpcError::already_exists("Destination already exists")),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(fs::rename(from, to)?)
    }

    pub fn delete(&self, path: &Path, permanent: bool) -> Result<(), RpcError> {
        let path = self.resolve_entry(path)?;
        self.protect_root(&path)?;
        let metadata = fs::symlink_metadata(&path)?;
        if permanent {
            if metadata.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::FileTypeExt;
                    if metadata.file_type().is_symlink_dir() {
                        return Ok(fs::remove_dir(path)?);
                    }
                }
                fs::remove_file(path)?;
            }
        } else {
            trash::delete(path)
                .map_err(|error| RpcError::unavailable(format!("Trash unavailable: {error}")))?;
        }
        Ok(())
    }
}

fn valid_path_components(path: &Path) -> bool {
    path.components().all(|component| match component {
        Component::ParentDir => false,
        #[cfg(windows)]
        Component::Prefix(prefix) => matches!(prefix.kind(), std::path::Prefix::Disk(_)),
        #[cfg(windows)]
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            let base = name
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end_matches(' ');
            let base = base.to_ascii_uppercase();
            let device = matches!(
                base.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) || base
                .strip_prefix("COM")
                .or_else(|| base.strip_prefix("LPT"))
                .is_some_and(|digit| {
                    matches!(
                        digit,
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                });
            !device && !name.contains(':') && !name.ends_with(['.', ' '])
        }
        _ => true,
    })
}

pub fn canonical_directory(path: &Path) -> Result<PathBuf, RpcError> {
    if !valid_path_components(path) {
        return Err(RpcError::path_outside_workspace(
            "Invalid workspace path component",
        ));
    }
    let path = vc_platform::canonicalize(path)?;
    if !fs::metadata(&path)?.is_dir() {
        return Err(RpcError::invalid_params("Path is not a directory"));
    }
    Ok(path)
}

fn describe(path: &Path, metadata: Metadata) -> Result<DirEntry, RpcError> {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_str()
        .ok_or_else(|| RpcError::unsupported("File name is not valid UTF-8"))?;
    let kind = if metadata.is_symlink() {
        FileKind::Symlink
    } else if metadata.is_dir() {
        FileKind::Dir
    } else {
        FileKind::File
    };
    Ok(DirEntry {
        name: name.into(),
        path: path_string(path)?,
        kind,
        size: metadata.len(),
        mtime_ms: mtime(&metadata)?,
    })
}

fn path_string(path: &Path) -> Result<String, RpcError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| RpcError::unsupported("Path is not valid UTF-8"))
}

fn mtime(metadata: &Metadata) -> Result<i64, RpcError> {
    Ok(match metadata.modified()?.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
    })
}

fn too_large(size: u64) -> RpcError {
    RpcError::too_large("File exceeds the byte limit")
        .with_details(serde_json::json!({ "size": size }))
}

#[cfg(test)]
mod tests;

fn persist_error(error: tempfile::PersistError) -> RpcError {
    #[cfg(windows)]
    if matches!(error.error.raw_os_error(), Some(32 | 33)) {
        return RpcError::permission_denied(
            "Another program has locked the file. Close it and try saving again.",
        );
    }
    error.error.into()
}
