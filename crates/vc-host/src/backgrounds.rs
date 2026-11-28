use super::{Host, Result, lock, store_error};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;
use vc_protocol::{
    BackgroundAddParams, BackgroundData, BackgroundId, BackgroundItem, BackgroundList, Empty,
    RpcError,
};

const MAX_IMAGE: usize = 16 * 1024 * 1024;

fn extension(mime: &str) -> Result<&'static str> {
    match mime {
        "image/png" => Ok("png"),
        "image/jpeg" => Ok("jpg"),
        "image/webp" => Ok("webp"),
        "image/gif" => Ok("gif"),
        _ => Err(RpcError::unsupported(
            "Choose a PNG, JPEG, WebP, or GIF image",
        )),
    }
}

fn detect(bytes: &[u8]) -> Result<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok("image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Ok("image/jpeg");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Ok("image/webp");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Ok("image/gif");
    }
    Err(RpcError::unsupported(
        "Choose a PNG, JPEG, WebP, or GIF image",
    ))
}

fn image_path(directory: &Path, id: &str, mime: &str) -> Result<PathBuf> {
    let id = Uuid::parse_str(id).map_err(|_| RpcError::not_found("Background image not found"))?;
    Ok(directory.join(format!("{id}.{}", extension(mime)?)))
}

fn too_large() -> RpcError {
    RpcError::too_large("Background images must be 16 MiB or smaller")
}
fn not_found() -> RpcError {
    RpcError::not_found("Background image not found")
}

impl Host {
    pub(super) fn backgrounds_list(&self, _: Empty) -> Result<BackgroundList> {
        Ok(BackgroundList {
            items: lock(&self.store)?.backgrounds().map_err(store_error)?,
        })
    }

    pub(super) fn backgrounds_add(&self, params: BackgroundAddParams) -> Result<BackgroundItem> {
        if params.data_base64.len() > MAX_IMAGE.div_ceil(3) * 4 {
            return Err(too_large());
        }
        let bytes = STANDARD
            .decode(params.data_base64.as_bytes())
            .map_err(|_| RpcError::invalid_params("Background image data is not valid base64"))?;
        if bytes.len() > MAX_IMAGE {
            return Err(too_large());
        }
        let mime = detect(&bytes)?;
        let name = params.name.trim().chars().take(120).collect();
        let id = Uuid::new_v4().to_string();
        let directory = self.data_dir.join("backgrounds");
        fs::create_dir_all(&directory)?;
        let path = image_path(&directory, &id, mime)?;
        let mut file = tempfile::NamedTempFile::new_in(&directory)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        let store = lock(&self.store)?;
        file.persist_noclobber(&path).map_err(|error| error.error)?;
        match store.add_background(id, name, mime.into(), bytes.len() as u64) {
            Ok(Some(item)) => Ok(item),
            result => {
                if let Err(error) = fs::remove_file(path) {
                    tracing::warn!(%error, "Could not clean up an unindexed background image");
                }
                result.map_err(store_error)?.ok_or_else(|| {
                    RpcError::invalid_params("A maximum of 100 background images can be stored")
                })
            }
        }
    }

    pub(super) fn backgrounds_get(&self, params: BackgroundId) -> Result<BackgroundData> {
        let store = lock(&self.store)?;
        let item = store
            .background(&params.id)
            .map_err(store_error)?
            .ok_or_else(not_found)?;
        let path = image_path(&self.data_dir.join("backgrounds"), &item.id, &item.mime)?;
        let mut bytes = Vec::with_capacity(item.size.min(MAX_IMAGE as u64) as usize);
        fs::File::open(path)?
            .take(MAX_IMAGE as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_IMAGE {
            return Err(too_large());
        }
        Ok(BackgroundData {
            data_base64: STANDARD.encode(bytes),
            mime: item.mime,
        })
    }

    pub(super) fn backgrounds_remove(&self, params: BackgroundId) -> Result<Empty> {
        let store = lock(&self.store)?;
        let item = store
            .background(&params.id)
            .map_err(store_error)?
            .ok_or_else(not_found)?;
        let directory = self.data_dir.join("backgrounds");
        let path = image_path(&directory, &item.id, &item.mime)?;
        let staged = match tempfile::tempdir_in(&directory) {
            Ok(temp) => Some(temp),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let mut moved = None;
        if let Some(temp) = &staged {
            let backup = temp.path().join("image");
            match fs::rename(&path, &backup) {
                Ok(()) => moved = Some(backup),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        match store.remove_background(&params.id) {
            Ok(true) => Ok(Empty {}),
            result => {
                if let Some(backup) = moved
                    && let Err(error) = fs::rename(&backup, &path)
                {
                    tracing::warn!(%error, "Could not roll back removal of a background image");
                    if let Some(staged) = staged {
                        let _ = staged.keep();
                    }
                }
                result.map_err(store_error)?;
                Err(not_found())
            }
        }
    }
}
