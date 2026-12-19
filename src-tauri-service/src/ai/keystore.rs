use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub trait KeyStore: Send + Sync {
    fn get_key(&self, name: &str) -> Result<String, String>;
    fn set_key(&self, name: &str, value: &str) -> Result<(), String>;
    fn delete_key(&self, name: &str) -> Result<(), String>;
}

pub struct WindowsCredentialStore;

impl KeyStore for WindowsCredentialStore {
    fn get_key(&self, name: &str) -> Result<String, String> {
        let entry = keyring::Entry::new("focusbrew", name)
            .map_err(|e| format!("Failed to create keyring entry: {e}"))?;

        entry.get_password()
            .map_err(|e| format!("Failed to read from keyring: {e}"))
    }

    fn set_key(&self, name: &str, value: &str) -> Result<(), String> {
        let entry = keyring::Entry::new("focusbrew", name)
            .map_err(|e| format!("Failed to create keyring entry: {e}"))?;

        entry.set_password(value)
            .map_err(|e| format!("Failed to write to keyring: {e}"))
    }

    fn delete_key(&self, name: &str) -> Result<(), String> {
        let entry = keyring::Entry::new("focusbrew", name)
            .map_err(|e| format!("Failed to create keyring entry: {e}"))?;

        entry.delete_password()
            .map_err(|e| format!("Failed to delete from keyring: {e}"))
    }
}

pub struct InMemoryKeyStore {
    keys: Arc<Mutex<HashMap<String, String>>>,
}

impl InMemoryKeyStore {
    pub fn new() -> Self {
        InMemoryKeyStore {
            keys: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl Default for InMemoryKeyStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyStore for InMemoryKeyStore {
    fn get_key(&self, name: &str) -> Result<String, String> {
        self.keys
            .lock()
            .map_err(|_| "Failed to lock keys".to_string())?
            .get(name)
            .cloned()
            .ok_or_else(|| format!("Key not found: {name}"))
    }

    fn set_key(&self, name: &str, value: &str) -> Result<(), String> {
        self.keys
            .lock()
            .map_err(|_| "Failed to lock keys".to_string())?
            .insert(name.to_string(), value.to_string());
        Ok(())
    }

    fn delete_key(&self, name: &str) -> Result<(), String> {
        self.keys
            .lock()
            .map_err(|_| "Failed to lock keys".to_string())?
            .remove(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_in_memory_keystore_set_and_get() {
        let store = InMemoryKeyStore::new();

        store.set_key("test-key", "test-value").unwrap();
        let value = store.get_key("test-key").unwrap();

        assert_eq!(value, "test-value");
    }

    #[test]
    fn test_in_memory_keystore_delete() {
        let store = InMemoryKeyStore::new();

        store.set_key("test-key", "test-value").unwrap();
        store.delete_key("test-key").unwrap();

        let result = store.get_key("test-key");
        assert!(result.is_err());
    }

    #[test]
    fn test_in_memory_keystore_get_nonexistent() {
        let store = InMemoryKeyStore::new();

        let result = store.get_key("nonexistent");
        assert!(result.is_err());
    }

    #[cfg(windows)]
    #[ignore]
    #[test]
    fn test_windows_credential_store_integration() {
        let store = WindowsCredentialStore;
        let test_key = "focusbrew-test-key-delete-me";
        let test_value = "test-secret-value";

        // Set
        store.set_key(test_key, test_value).expect("Failed to set key");

        // Get
        let retrieved = store.get_key(test_key).expect("Failed to get key");
        assert_eq!(retrieved, test_value);

        // Delete
        store.delete_key(test_key).expect("Failed to delete key");

        // Verify deleted
        let result = store.get_key(test_key);
        assert!(result.is_err());
    }
}
