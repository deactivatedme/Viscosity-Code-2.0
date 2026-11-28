use std::{fs, io, path::Path};
use vc_protocol::RpcError;

use crate::PathPolicy;

impl PathPolicy {
    pub fn copy(&self, from: &Path, to: &Path) -> Result<(), RpcError> {
        let from = self.copy_path(from)?;
        let to = self.copy_path(to)?;
        let metadata = fs::symlink_metadata(&from)?;
        if metadata.is_dir() && to.starts_with(&from) {
            return Err(RpcError::invalid_params(
                "Cannot copy a directory into itself",
            ));
        }
        copy_entry(&from, &to, &metadata)
    }

    fn copy_path(&self, path: &Path) -> Result<std::path::PathBuf, RpcError> {
        // Authorize the parent when copying a link entry without dereferencing it.
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
            && let Ok(parent) = self.resolve(parent)
        {
            return Ok(parent.join(name));
        }
        self.resolve_entry(path)
    }
}

fn copy_entry(from: &Path, to: &Path, metadata: &fs::Metadata) -> Result<(), RpcError> {
    if metadata.is_symlink() {
        let target = fs::read_link(from)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, to)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
            if metadata.file_type().is_symlink_dir() {
                symlink_dir(target, to)?;
            } else {
                symlink_file(target, to)?;
            }
        }
    } else if metadata.is_dir() {
        fs::create_dir(to)?;
        let result = (|| {
            for entry in fs::read_dir(from)? {
                let entry = entry?;
                copy_entry(
                    &entry.path(),
                    &to.join(entry.file_name()),
                    &entry.metadata()?,
                )?;
            }
            Ok(fs::set_permissions(to, metadata.permissions())?)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(to);
        }
        return result;
    } else if metadata.is_file() {
        let mut source = fs::File::open(from)?;
        let parent = to
            .parent()
            .ok_or_else(|| RpcError::invalid_params("Copy destination needs a parent"))?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        io::copy(&mut source, &mut temp)?;
        temp.as_file().set_permissions(metadata.permissions())?;
        temp.persist_noclobber(to).map_err(|error| error.error)?;
    } else {
        return Err(RpcError::unsupported("Cannot copy this file type"));
    }
    Ok(())
}
