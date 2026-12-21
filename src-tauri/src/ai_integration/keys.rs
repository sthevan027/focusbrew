//! As duas chaves do serviço de IA, no cofre do sistema (os mesmos nomes que
//! `src-tauri-service/src/ai/auth.rs` lê). Nenhum valor vai para log ou erro.

/// Vai para o arquivo do Claude: só serve para enviar eventos.
pub const HOOK_KEY: &str = "ai-hook-key";
/// Lê estado e relatório: nunca sai do Rust.
pub const APP_KEY: &str = "ai-app-key";

const SERVICE: &str = "focusbrew";
const VAULT_ERROR: &str = "Não consegui usar o cofre de senhas do Windows.";

pub trait Vault: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
    fn delete(&self, name: &str) -> Result<(), String>;
}

pub struct Keyring;

fn entry(name: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, name).map_err(|_| VAULT_ERROR.to_string())
}

impl Vault for Keyring {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        match entry(name)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(VAULT_ERROR.to_string()),
        }
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        entry(name)?.set_password(value).map_err(|_| VAULT_ERROR.to_string())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        match entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(VAULT_ERROR.to_string()),
        }
    }
}

/// 32 bytes do gerador seguro do sistema, em hexadecimal.
fn new_key() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Não consegui gerar uma chave segura.".to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn get_or_create(vault: &dyn Vault, name: &str) -> Result<String, String> {
    if let Some(key) = vault.get(name)?.filter(|k| !k.is_empty()) {
        return Ok(key);
    }
    let key = new_key()?;
    vault.set(name, &key)?;
    Ok(key)
}

/// Cria as que faltam e devolve a do hook.
pub fn ensure(vault: &dyn Vault) -> Result<String, String> {
    get_or_create(vault, APP_KEY)?;
    get_or_create(vault, HOOK_KEY)
}

pub fn remove(vault: &dyn Vault) -> Result<(), String> {
    let hook = vault.delete(HOOK_KEY);
    let app = vault.delete(APP_KEY);
    hook.and(app)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    pub(crate) struct MemoryVault(pub Mutex<HashMap<String, String>>);

    impl Vault for MemoryVault {
        fn get(&self, name: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(name).cloned())
        }
        fn set(&self, name: &str, value: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(name.into(), value.into());
            Ok(())
        }
        fn delete(&self, name: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(name);
            Ok(())
        }
    }

    #[test]
    fn both_keys_are_created_once_are_different_and_long() {
        let vault = MemoryVault::default();
        let hook = ensure(&vault).unwrap();
        assert_eq!(ensure(&vault).unwrap(), hook);
        let app = vault.get(APP_KEY).unwrap().unwrap();
        assert_ne!(hook, app);
        assert_eq!((hook.len(), app.len()), (64, 64));
        remove(&vault).unwrap();
        assert!(vault.0.lock().unwrap().is_empty());
        assert_ne!(ensure(&vault).unwrap(), hook);
    }
}
