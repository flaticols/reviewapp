use std::path::PathBuf;

/// Where the sign-in keeps its records: the host id, the registration, the tokens.
pub trait Secrets: Send + Sync + 'static {
    /// The record `key`, or `None` when there is none.
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    /// Replaces the record `key`.
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    /// Removes the record `key`; removing a missing one is fine.
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// Records in the macOS Keychain, one item each.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeychainSecrets;

impl Secrets for KeychainSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        keychain::read_api_key(key).map_err(|error| error.to_string())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        keychain::store_api_key(key, value).map_err(|error| error.to_string())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        keychain::delete_api_key(key).map_err(|error| error.to_string())
    }
}

/// Records as owner-only files in a folder, for tests.
#[derive(Clone, Debug)]
pub struct FileSecrets {
    dir: PathBuf,
}

impl FileSecrets {
    /// Records under `dir`, created when first written.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

impl Secrets for FileSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        match std::fs::read_to_string(self.dir.join(key)) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
        let partial = self.dir.join(format!("{key}.partial"));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&partial)
            .map_err(|error| error.to_string())?;
        file.write_all(value.as_bytes())
            .map_err(|error| error.to_string())?;
        std::fs::rename(partial, self.dir.join(key)).map_err(|error| error.to_string())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        match std::fs::remove_file(self.dir.join(key)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }
}
