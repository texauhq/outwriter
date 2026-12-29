use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use sha2::{Digest, Sha256};

use crate::EngineError;
pub use crate::models::VaultMode;

const VAULT_MAGIC: &[u8; 4] = b"OWV1";
const NONCE_LEN: usize = 12;

pub trait SecretStore: Send + Sync {
    fn get_secret(&self, key: &str) -> Result<Option<String>, EngineError>;
    fn set_secret(&self, key: &str, val: &str) -> Result<(), EngineError>;
    fn delete_secret(&self, key: &str) -> Result<(), EngineError>;
}

#[derive(Debug)]
enum KeyringOpError {
    NoEntry,
    Other(String),
}

trait KeyringBackend: Send + Sync {
    fn get_password(&self, service: &str, key: &str) -> Result<String, KeyringOpError>;
    fn set_password(&self, service: &str, key: &str, val: &str) -> Result<(), KeyringOpError>;
    fn delete_credential(&self, service: &str, key: &str) -> Result<(), KeyringOpError>;
}

struct SystemKeyringBackend;

impl KeyringBackend for SystemKeyringBackend {
    fn get_password(&self, service: &str, key: &str) -> Result<String, KeyringOpError> {
        let entry = keyring::Entry::new(service, key)
            .map_err(|e| KeyringOpError::Other(format!("keyring entry init error: {e}")))?;
        match entry.get_password() {
            Ok(val) => Ok(val),
            Err(keyring::Error::NoEntry) => Err(KeyringOpError::NoEntry),
            Err(other) => Err(KeyringOpError::Other(other.to_string())),
        }
    }

    fn set_password(&self, service: &str, key: &str, val: &str) -> Result<(), KeyringOpError> {
        let entry = keyring::Entry::new(service, key)
            .map_err(|e| KeyringOpError::Other(format!("keyring entry init error: {e}")))?;
        entry
            .set_password(val)
            .map_err(|e| KeyringOpError::Other(e.to_string()))
    }

    fn delete_credential(&self, service: &str, key: &str) -> Result<(), KeyringOpError> {
        let entry = keyring::Entry::new(service, key)
            .map_err(|e| KeyringOpError::Other(format!("keyring entry init error: {e}")))?;
        match entry.delete_credential() {
            Ok(()) => Ok(()),
            Err(keyring::Error::NoEntry) => Err(KeyringOpError::NoEntry),
            Err(other) => Err(KeyringOpError::Other(other.to_string())),
        }
    }
}

struct AdvisoryFileLock {
    file: File,
}

impl AdvisoryFileLock {
    fn acquire_exclusive(lock_path: &Path) -> Result<Self, EngineError> {
        if let Some(parent) = lock_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let file = open_lock_file(lock_path)?;

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let fd = file.as_raw_fd();
            loop {
                // SAFETY: `fd` is a valid open file descriptor owned by `file` for the duration of this call.
                let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
                if rc == 0 {
                    break;
                }
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(EngineError::Io(err));
            }
        }

        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
            let mut overlapped = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: core::ptr::null_mut(),
            };
            // SAFETY: `file.as_raw_handle()` is a valid Win32 file handle and `overlapped` is a zero-initialized OVERLAPPED struct.
            let ok = unsafe {
                LockFileEx(
                    file.as_raw_handle(),
                    LOCKFILE_EXCLUSIVE_LOCK,
                    0,
                    u32::MAX,
                    u32::MAX,
                    &mut overlapped,
                )
            };
            if ok == 0 {
                return Err(EngineError::Io(std::io::Error::last_os_error()));
            }
        }

        Ok(Self { file })
    }
}

impl Drop for AdvisoryFileLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: `self.file` owns a valid file descriptor until `Drop` completes.
            let _ = unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
        }

        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            let mut overlapped = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: core::ptr::null_mut(),
            };
            // SAFETY: `self.file.as_raw_handle()` is valid and unlocks the exact range locked in `acquire_exclusive`.
            let _ = unsafe {
                UnlockFileEx(
                    self.file.as_raw_handle(),
                    0,
                    u32::MAX,
                    u32::MAX,
                    &mut overlapped,
                )
            };
        }
    }
}

#[cfg(windows)]
#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    h_event: *mut core::ffi::c_void,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LockFileEx(
        h_file: *mut core::ffi::c_void,
        dw_flags: u32,
        dw_reserved: u32,
        n_number_of_bytes_to_lock_low: u32,
        n_number_of_bytes_to_lock_high: u32,
        lp_overlapped: *mut Overlapped,
    ) -> i32;

    fn UnlockFileEx(
        h_file: *mut core::ffi::c_void,
        dw_reserved: u32,
        n_number_of_bytes_to_unlock_low: u32,
        n_number_of_bytes_to_unlock_high: u32,
        lp_overlapped: *mut Overlapped,
    ) -> i32;
}

fn open_lock_file(path: &Path) -> Result<File, std::io::Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
    }

    #[cfg(not(unix))]
    {
        std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
    }
}

struct FileVaultBackend {
    path: PathBuf,
    key: [u8; 32],
    lock: Mutex<()>,
}

impl Drop for FileVaultBackend {
    fn drop(&mut self) {
        self.key.fill(0);
    }
}

impl FileVaultBackend {
    fn new(path: impl AsRef<Path>, master_key_material: &[u8]) -> Self {
        let digest = Sha256::digest(master_key_material);
        let mut key = [0_u8; 32];
        key.copy_from_slice(&digest);
        Self {
            path: path.as_ref().to_path_buf(),
            key,
            lock: Mutex::new(()),
        }
    }

    fn lock_file_path(&self) -> PathBuf {
        let mut os = self.path.as_os_str().to_os_string();
        os.push(".lock");
        PathBuf::from(os)
    }

    fn acquire_guards(&self) -> Result<(std::sync::MutexGuard<'_, ()>, AdvisoryFileLock), EngineError> {
        let mutex_guard = self
            .lock
            .lock()
            .map_err(|_| EngineError::Vault("vault mutex poisoned".to_string()))?;
        let file_lock = AdvisoryFileLock::acquire_exclusive(&self.lock_file_path())?;
        Ok((mutex_guard, file_lock))
    }

    fn read_map_locked(&self) -> Result<BTreeMap<String, String>, EngineError> {
        if !self.path.exists() {
            return Ok(BTreeMap::new());
        }
        let raw = std::fs::read(&self.path)?;
        if raw.len() < VAULT_MAGIC.len() + NONCE_LEN + 16 {
            return Err(EngineError::Vault(
                "corrupted vault file: payload shorter than header + tag".to_string(),
            ));
        }
        if &raw[..VAULT_MAGIC.len()] != VAULT_MAGIC {
            return Err(EngineError::Vault(
                "invalid vault header magic".to_string(),
            ));
        }
        let nonce_start = VAULT_MAGIC.len();
        let ct_start = nonce_start + NONCE_LEN;
        let nonce = Nonce::from_slice(&raw[nonce_start..ct_start]);
        let ciphertext = &raw[ct_start..];

        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| EngineError::Vault(format!("cipher init failed: {e}")))?;
        let plaintext = cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad: VAULT_MAGIC,
                },
            )
            .map_err(|_| {
                EngineError::Vault(
                    "vault decryption failed (wrong master key or tampered file)".to_string(),
                )
            })?;

        let map: BTreeMap<String, String> = serde_json::from_slice(&plaintext)
            .map_err(|e| EngineError::Vault(format!("invalid decrypted vault JSON: {e}")))?;
        Ok(map)
    }

    fn write_map_locked(&self, map: &BTreeMap<String, String>) -> Result<(), EngineError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let mut plaintext = serde_json::to_vec(map)?;
        let mut nonce_bytes = [0_u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| EngineError::Vault(format!("cipher init failed: {e}")))?;
        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: &plaintext,
                    aad: VAULT_MAGIC,
                },
            )
            .map_err(|_| EngineError::Vault("vault encryption failed".to_string()))?;
        plaintext.fill(0);

        let mut out = Vec::with_capacity(VAULT_MAGIC.len() + NONCE_LEN + ciphertext.len());
        out.extend_from_slice(VAULT_MAGIC);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);

        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("secrets.vault");
        let parent_dir = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let tmp_path = parent_dir.join(format!(
            ".{file_name}.{}.tmp",
            crate::models::new_uuid_v7()
        ));

        if let Err(err) = write_private_bytes(&tmp_path, &out) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(EngineError::Io(err));
        }
        if let Err(err) = std::fs::rename(&tmp_path, &self.path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(EngineError::Io(err));
        }
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<String>, EngineError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let (_m_guard, _f_guard) = self.acquire_guards()?;
        let map = self.read_map_locked()?;
        Ok(map.get(key).cloned())
    }

    fn set(&self, key: &str, val: &str) -> Result<(), EngineError> {
        let (_m_guard, _f_guard) = self.acquire_guards()?;
        let mut map = self.read_map_locked()?;
        map.insert(key.to_string(), val.to_string());
        self.write_map_locked(&map)
    }

    fn delete(&self, key: &str) -> Result<(), EngineError> {
        if !self.path.exists() {
            return Ok(());
        }
        let (_m_guard, _f_guard) = self.acquire_guards()?;
        if !self.path.exists() {
            return Ok(());
        }
        let mut map = self.read_map_locked()?;
        if map.remove(key).is_some() {
            self.write_map_locked(&map)?;
        }
        Ok(())
    }
}

fn write_private_bytes(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;

        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }

    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)
    }
}

enum VaultInner {
    EncryptedFile(FileVaultBackend),
    Keyring {
        service_name: String,
        keyring_ops: Box<dyn KeyringBackend>,
        fallback: Option<FileVaultBackend>,
    },
}

struct VaultState {
    mode: VaultMode,
    inner: VaultInner,
}

pub struct Vault {
    state: RwLock<VaultState>,
}

impl Vault {
    pub fn new_file(vault_path: impl AsRef<Path>, master_key_material: &[u8]) -> Self {
        Self {
            state: RwLock::new(VaultState {
                mode: VaultMode::EncryptedFile,
                inner: VaultInner::EncryptedFile(FileVaultBackend::new(
                    vault_path,
                    master_key_material,
                )),
            }),
        }
    }

    pub fn new_keyring(service_name: impl Into<String>) -> Self {
        Self {
            state: RwLock::new(VaultState {
                mode: VaultMode::Keyring,
                inner: VaultInner::Keyring {
                    service_name: service_name.into(),
                    keyring_ops: Box::new(SystemKeyringBackend),
                    fallback: None,
                },
            }),
        }
    }

    pub fn new_keyring_with_fallback(
        service_name: impl Into<String>,
        vault_path: impl AsRef<Path>,
        master_key_material: &[u8],
    ) -> Self {
        Self {
            state: RwLock::new(VaultState {
                mode: VaultMode::Keyring,
                inner: VaultInner::Keyring {
                    service_name: service_name.into(),
                    keyring_ops: Box::new(SystemKeyringBackend),
                    fallback: Some(FileVaultBackend::new(vault_path, master_key_material)),
                },
            }),
        }
    }

    #[cfg(test)]
    fn new_custom_keyring_with_fallback(
        service_name: impl Into<String>,
        keyring_ops: Box<dyn KeyringBackend>,
        vault_path: impl AsRef<Path>,
        master_key_material: &[u8],
    ) -> Self {
        Self {
            state: RwLock::new(VaultState {
                mode: VaultMode::Keyring,
                inner: VaultInner::Keyring {
                    service_name: service_name.into(),
                    keyring_ops,
                    fallback: Some(FileVaultBackend::new(vault_path, master_key_material)),
                },
            }),
        }
    }

    /// Atomically replaces the underlying vault backend in place so all existing `Arc<Vault>`
    /// holders immediately switch vault modes/paths on machine settings reload.
    pub fn replace(&self, next: Vault) {
        let next_state = match next.state.into_inner() {
            Ok(s) => s,
            Err(poisoned) => poisoned.into_inner(),
        };
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = next_state;
    }

    pub fn mode(&self) -> VaultMode {
        let guard = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.mode
    }

    pub fn get_secret(&self, key: &str) -> Result<Option<String>, EngineError> {
        if key.trim().is_empty() {
            return Err(EngineError::Validation(
                "secret key must not be empty".to_string(),
            ));
        }

        let guard = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        match &guard.inner {
            VaultInner::EncryptedFile(file) => file.get(key),
            VaultInner::Keyring {
                service_name,
                keyring_ops,
                fallback,
            } => match keyring_ops.get_password(service_name, key) {
                Ok(val) => Ok(Some(val)),
                Err(KeyringOpError::NoEntry) => {
                    if let Some(fb) = fallback {
                        fb.get(key)
                    } else {
                        Ok(None)
                    }
                }
                Err(KeyringOpError::Other(msg)) => {
                    if let Some(fb) = fallback {
                        fb.get(key)
                    } else {
                        Err(EngineError::Vault(format!("keyring read error: {msg}")))
                    }
                }
            },
        }
    }

    pub fn set_secret(&self, key: &str, val: &str) -> Result<(), EngineError> {
        if key.trim().is_empty() {
            return Err(EngineError::Validation(
                "secret key must not be empty".to_string(),
            ));
        }

        let guard = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        match &guard.inner {
            VaultInner::EncryptedFile(file) => file.set(key, val),
            VaultInner::Keyring {
                service_name,
                keyring_ops,
                fallback,
            } => match keyring_ops.set_password(service_name, key, val) {
                Ok(()) => {
                    // Best-effort purge any older fallback entry on disk so rotated/revoked secrets
                    // cannot resurrect if the OS keyring later locks or loses the entry.
                    if let Some(fb) = fallback {
                        let _ = fb.delete(key);
                    }
                    Ok(())
                }
                Err(KeyringOpError::NoEntry) | Err(KeyringOpError::Other(_)) => {
                    if let Some(fb) = fallback {
                        fb.set(key, val)
                    } else {
                        Err(EngineError::Vault(
                            "keyring write error: failed storing secret in OS keyring".to_string(),
                        ))
                    }
                }
            },
        }
    }

    pub fn delete_secret(&self, key: &str) -> Result<(), EngineError> {
        if key.trim().is_empty() {
            return Err(EngineError::Validation(
                "secret key must not be empty".to_string(),
            ));
        }

        let guard = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        match &guard.inner {
            VaultInner::EncryptedFile(file) => file.delete(key),
            VaultInner::Keyring {
                service_name,
                keyring_ops,
                fallback,
            } => {
                let kr_res = match keyring_ops.delete_credential(service_name, key) {
                    Ok(()) | Err(KeyringOpError::NoEntry) => Ok(()),
                    Err(KeyringOpError::Other(msg)) => {
                        Err(EngineError::Vault(format!("keyring delete error: {msg}")))
                    }
                };

                // Always clean up fallback on disk so disk never retains a deleted secret either.
                let fb_res = fallback.as_ref().map(|fb| fb.delete(key)).transpose();

                // If keyring deletion failed with anything other than NoEntry, surface that error
                // rather than returning Ok(()) while the secret stays alive in the OS keyring.
                kr_res?;
                fb_res?;
                Ok(())
            }
        }
    }
}

impl SecretStore for Vault {
    fn get_secret(&self, key: &str) -> Result<Option<String>, EngineError> {
        Vault::get_secret(self, key)
    }

    fn set_secret(&self, key: &str, val: &str) -> Result<(), EngineError> {
        Vault::set_secret(self, key, val)
    }

    fn delete_secret(&self, key: &str) -> Result<(), EngineError> {
        Vault::delete_secret(self, key)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn encrypted_file_vault_roundtrips_and_never_writes_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let vault_path = dir.path().join("secrets.vault");
        let vault = Vault::new_file(&vault_path, b"32-byte-test-master-key-material!");
        vault
            .set_secret("outrank_webhook_acmeapi", "outr_secret_token_123")
            .unwrap();
        let raw = std::fs::read(&vault_path).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("outr_secret_token_123"));
        assert!(!String::from_utf8_lossy(&raw).contains("outrank_webhook_acmeapi"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&vault_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(
            vault.get_secret("outrank_webhook_acmeapi").unwrap().as_deref(),
            Some("outr_secret_token_123")
        );
    }

    #[test]
    fn encrypted_file_vault_supports_delete_missing_keys_and_rejects_wrong_key_or_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let vault_path = dir.path().join("secrets.vault");
        let vault = Vault::new_file(&vault_path, b"correct-master-key");

        assert_eq!(vault.get_secret("nonexistent").unwrap(), None);

        vault.set_secret("key_a", "secret_value_a").unwrap();
        vault.set_secret("key_b", "secret_value_b").unwrap();
        assert_eq!(
            vault.get_secret("key_a").unwrap().as_deref(),
            Some("secret_value_a")
        );
        assert_eq!(
            vault.get_secret("key_b").unwrap().as_deref(),
            Some("secret_value_b")
        );

        vault.delete_secret("key_a").unwrap();
        assert_eq!(vault.get_secret("key_a").unwrap(), None);
        assert_eq!(
            vault.get_secret("key_b").unwrap().as_deref(),
            Some("secret_value_b")
        );

        // Wrong master key must fail authenticated decryption
        let wrong_vault = Vault::new_file(&vault_path, b"wrong-master-key");
        assert!(matches!(
            wrong_vault.get_secret("key_b"),
            Err(EngineError::Vault(_))
        ));

        // Corrupting ciphertext byte on disk must fail AES-GCM authentication tag
        let mut raw = std::fs::read(&vault_path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xFF;
        std::fs::write(&vault_path, &raw).unwrap();
        assert!(matches!(
            wrong_vault.get_secret("key_b"),
            Err(EngineError::Vault(_))
        ));
    }

    struct ControllableKeyring {
        locked: Arc<AtomicBool>,
        fail_delete: Arc<AtomicBool>,
        entries: Arc<Mutex<HashMap<String, String>>>,
    }

    impl KeyringBackend for ControllableKeyring {
        fn get_password(&self, service: &str, key: &str) -> Result<String, KeyringOpError> {
            if self.locked.load(Ordering::SeqCst) {
                return Err(KeyringOpError::Other("keychain is locked".to_string()));
            }
            let guard = self.entries.lock().unwrap();
            guard
                .get(&format!("{service}:{key}"))
                .cloned()
                .ok_or(KeyringOpError::NoEntry)
        }

        fn set_password(&self, service: &str, key: &str, val: &str) -> Result<(), KeyringOpError> {
            if self.locked.load(Ordering::SeqCst) {
                return Err(KeyringOpError::Other("keychain is locked".to_string()));
            }
            self.entries
                .lock()
                .unwrap()
                .insert(format!("{service}:{key}"), val.to_string());
            Ok(())
        }

        fn delete_credential(&self, service: &str, key: &str) -> Result<(), KeyringOpError> {
            if self.fail_delete.load(Ordering::SeqCst) {
                return Err(KeyringOpError::Other(
                    "keychain denied delete while locked".to_string(),
                ));
            }
            let removed = self
                .entries
                .lock()
                .unwrap()
                .remove(&format!("{service}:{key}"));
            match removed {
                Some(_) => Ok(()),
                None => Err(KeyringOpError::NoEntry),
            }
        }
    }

    #[test]
    fn keyring_with_fallback_purges_stale_disk_entry_after_keyring_write_and_surfaces_keyring_delete_errors()
    {
        let dir = tempfile::tempdir().unwrap();
        let vault_path = dir.path().join("secrets.vault");
        let master_key = b"fallback-master-key-32-bytes-123";

        let locked = Arc::new(AtomicBool::new(true));
        let fail_delete = Arc::new(AtomicBool::new(false));
        let entries = Arc::new(Mutex::new(HashMap::new()));

        let vault = Vault::new_custom_keyring_with_fallback(
            "com.outwriter.test",
            Box::new(ControllableKeyring {
                locked: locked.clone(),
                fail_delete: fail_delete.clone(),
                entries: entries.clone(),
            }),
            &vault_path,
            master_key,
        );
        let disk_only = Vault::new_file(&vault_path, master_key);

        // 1. Keyring initially locked -> writes old token v1 to fallback file
        vault.set_secret("api_token", "revoked_v1_token").unwrap();
        assert_eq!(
            disk_only.get_secret("api_token").unwrap().as_deref(),
            Some("revoked_v1_token")
        );

        // 2. Keyring unlocks -> rotating secret to v2 writes to keyring AND deletes stale v1 from disk fallback
        locked.store(false, Ordering::SeqCst);
        vault.set_secret("api_token", "rotated_v2_token").unwrap();
        assert_eq!(
            vault.get_secret("api_token").unwrap().as_deref(),
            Some("rotated_v2_token")
        );
        assert_eq!(
            disk_only.get_secret("api_token").unwrap(),
            None,
            "stale fallback value must be purged from secrets.vault after keyring write succeeds"
        );

        // 3. Even if keyring entry later disappears (NoEntry) or keyring relocks, old v1 MUST NOT resurrect
        entries.lock().unwrap().clear();
        assert_eq!(vault.get_secret("api_token").unwrap(), None);

        // 4. Write to both keyring and disk, then simulate keyring delete failure:
        // delete_secret must clean up fallback on disk AND return Err rather than silently succeeding
        vault.set_secret("live_secret", "keep_safe").unwrap();
        disk_only.set_secret("live_secret", "disk_copy").unwrap();
        fail_delete.store(true, Ordering::SeqCst);

        let del_err = vault.delete_secret("live_secret").unwrap_err();
        assert!(
            matches!(del_err, EngineError::Vault(ref msg) if msg.contains("keyring delete error")),
            "expected Vault error when keyring delete fails, got {del_err:?}"
        );
        assert_eq!(
            disk_only.get_secret("live_secret").unwrap(),
            None,
            "fallback disk copy should still be cleaned up even when keyring delete fails"
        );

        // 5. Once keyring delete succeeds (and even on NoEntry), delete_secret returns Ok(())
        fail_delete.store(false, Ordering::SeqCst);
        vault.delete_secret("live_secret").unwrap();
        vault.delete_secret("live_secret").unwrap();
        assert_eq!(vault.get_secret("live_secret").unwrap(), None);
    }

    #[test]
    fn multi_instance_concurrent_file_vault_writes_preserve_all_updates_via_advisory_lock() {
        let dir = tempfile::tempdir().unwrap();
        let vault_path = dir.path().join("secrets.vault");
        let master_key = b"concurrent-cross-instance-key-32";

        let num_workers = 8_usize;
        let keys_per_worker = 20_usize;
        let mut handles = Vec::with_capacity(num_workers);

        for worker_id in 0..num_workers {
            let path_clone = vault_path.clone();
            handles.push(std::thread::spawn(move || {
                // Separate Vault::new_file instance per worker with independent in-process Mutex
                // so only the OS advisory `.lock` file + unique `.tmp` filenames prevent lost updates.
                let independent_vault = Vault::new_file(&path_clone, master_key);
                for idx in 0..keys_per_worker {
                    let key = format!("worker_{worker_id}_key_{idx}");
                    let val = format!("secret_val_{worker_id}_{idx}");
                    independent_vault.set_secret(&key, &val).unwrap();
                }
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        let verifier = Vault::new_file(&vault_path, master_key);
        for worker_id in 0..num_workers {
            for idx in 0..keys_per_worker {
                let key = format!("worker_{worker_id}_key_{idx}");
                let expected = format!("secret_val_{worker_id}_{idx}");
                assert_eq!(
                    verifier.get_secret(&key).unwrap().as_deref(),
                    Some(expected.as_str()),
                    "lost update detected for {key}"
                );
            }
        }

        // Confirm zero leftover `.tmp` files remain in the vault directory
        let leftover_tmps: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            leftover_tmps.is_empty(),
            "unexpected leftover temp files: {leftover_tmps:?}"
        );
    }
}
