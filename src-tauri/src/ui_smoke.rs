//! Desktop debug-only file handshake. Paths come from the opted-in test process.
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};
use vc_protocol::RpcError;

pub(crate) struct UiSmoke {
    pub plan: Value,
    directory: PathBuf,
}

impl UiSmoke {
    pub(crate) fn load() -> io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("VISCOSITY_UI_SMOKE") else {
            return Ok(None);
        };
        let path = fs::canonicalize(path)?;
        let directory = path
            .parent()
            .ok_or_else(|| io::Error::other("Smoke plan needs a directory"))?;
        let plan = serde_json::from_slice(&fs::read(&path)?)?;
        Ok(Some(Self {
            plan,
            directory: directory.to_owned(),
        }))
    }

    pub(crate) fn invoke(&self, method: &str, params: &Value) -> Result<Value, RpcError> {
        if let Some(file) = match method {
            "host.smokeFailure" => Some("plan-error.json"),
            "host.smokeComplete" => Some("plan-result.json"),
            _ => None,
        } {
            self.write(file, params)?;
            return Ok(Value::Null);
        }
        let mark = params["mark"]
            .as_str()
            .filter(|mark| {
                !mark.is_empty()
                    && mark.len() <= 64
                    && mark
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
            .ok_or_else(|| RpcError::invalid_params("Invalid smoke mark"))?;
        match method {
            "host.smokeMark" => {
                let mut diagnostics = params["diagnostics"]
                    .as_object()
                    .cloned()
                    .ok_or_else(|| RpcError::invalid_params("Expected smoke diagnostics"))?;
                diagnostics.insert("pid".into(), std::process::id().into());
                diagnostics.insert(
                    "webviewVersion".into(),
                    tauri::webview_version().ok().into(),
                );
                self.write(&format!("{mark}.ready"), &Value::Object(diagnostics))?;
                Ok(Value::Null)
            }
            "host.smokeDone" => Ok(Value::Bool(
                self.directory.join(format!("{mark}.done")).is_file(),
            )),
            _ => Err(RpcError::method_not_found("Unknown smoke operation")),
        }
    }

    fn write(&self, name: &str, value: &Value) -> io::Result<()> {
        let bytes = serde_json::to_vec(value)?;
        let tmp = self.directory.join(format!(".{name}.tmp"));
        let mut file = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        file.write_all(&bytes)?;
        drop(file);
        fs::rename(tmp, self.directory.join(name))
    }
}
