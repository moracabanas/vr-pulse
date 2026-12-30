use crate::paths::active_state_path;
use std::fs;
use std::path::PathBuf;
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::{ActiveSnapshot, StateStorePort};

pub struct FileStateStore {
    path: PathBuf,
}

impl Default for FileStateStore {
    fn default() -> Self {
        Self::new(active_state_path())
    }
}

impl FileStateStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl StateStorePort for FileStateStore {
    fn save_snapshot(&self, snapshot: &ActiveSnapshot) -> Result<(), DomainError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| DomainError::Store(format!("failed creating state dir: {err}")))?;
        }
        let encoded = serde_json::to_vec_pretty(snapshot)
            .map_err(|err| DomainError::Store(format!("failed serializing snapshot: {err}")))?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, encoded)
            .map_err(|err| DomainError::Store(format!("failed writing snapshot temp: {err}")))?;
        fs::rename(&tmp, &self.path).or_else(|_| {
            let _ = fs::remove_file(&self.path);
            fs::rename(&tmp, &self.path)
                .map_err(|err| DomainError::Store(format!("failed committing snapshot: {err}")))
        })
    }

    fn load_snapshot(&self) -> Result<Option<ActiveSnapshot>, DomainError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let raw = fs::read(&self.path)
            .map_err(|err| DomainError::Store(format!("failed reading snapshot: {err}")))?;
        let parsed: ActiveSnapshot = serde_json::from_slice(&raw)
            .map_err(|err| DomainError::Store(format!("corrupt snapshot json: {err}")))?;
        Ok(Some(parsed))
    }

    fn clear_snapshot(&self) -> Result<(), DomainError> {
        if self.path.exists() {
            fs::remove_file(&self.path)
                .map_err(|err| DomainError::Store(format!("failed removing snapshot: {err}")))?;
        }
        Ok(())
    }
}
