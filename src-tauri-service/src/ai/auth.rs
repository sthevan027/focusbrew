use axum::http::StatusCode;
use axum::http::HeaderMap;
use std::sync::Arc;
use tokio::sync::Mutex;
use crate::storage::Storage;

#[derive(Clone)]
pub struct AuthKeys {
    pub hook_key: String,
    pub app_key: Arc<Mutex<Option<String>>>,
}

impl AuthKeys {
    pub fn new(hook_key: String) -> Self {
        AuthKeys {
            hook_key,
            app_key: Arc::new(Mutex::new(None)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyScope {
    Hook,
    App,
}

pub async fn validate_bearer_token(
    headers: &HeaderMap,
    keys: &AuthKeys,
    required_scope: KeyScope,
) -> Result<(), StatusCode> {
    let auth_header = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");

    if !auth_header.starts_with("Bearer ") {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let token = &auth_header[7..];

    match required_scope {
        KeyScope::Hook => {
            if token == keys.hook_key {
                Ok(())
            } else {
                Err(StatusCode::UNAUTHORIZED)
            }
        }
        KeyScope::App => {
            let app_key = keys.app_key.lock().await;
            if let Some(key) = app_key.as_ref() {
                if token == key {
                    Ok(())
                } else {
                    Err(StatusCode::UNAUTHORIZED)
                }
            } else {
                Err(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }
}

pub async fn ensure_app_key_exists(keys: &AuthKeys) -> Result<String, StatusCode> {
    let mut app_key = keys.app_key.lock().await;

    if let Some(key) = app_key.as_ref() {
        return Ok(key.clone());
    }

    // Try to read from Windows Credential Manager
    match read_app_key_from_credential_manager() {
        Ok(key) => {
            *app_key = Some(key.clone());
            Ok(key)
        }
        Err(_) => {
            // Generate new key
            let new_key = generate_random_key();
            *app_key = Some(new_key.clone());

            // Try to store in Windows Credential Manager
            let _ = store_app_key_in_credential_manager(&new_key);

            Ok(new_key)
        }
    }
}

fn generate_random_key() -> String {
    use std::fmt::Write;
    let bytes = random_bytes(32);
    let mut hex = String::with_capacity(64);
    for &byte in &bytes {
        let _ = write!(hex, "{:02x}", byte);
    }
    hex
}

fn random_bytes(len: usize) -> Vec<u8> {
    // Note: In production, use a proper random source
    // For now, using a simple approach; will be replaced with proper RNG
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();

    let mut bytes = vec![0u8; len];
    let mut seed = nanos as u64;
    for i in 0..len {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        bytes[i] = (seed >> 8) as u8;
    }
    bytes
}

fn read_app_key_from_credential_manager() -> Result<String, String> {
    // TODO: Implement Windows Credential Manager integration
    // For now, return error to trigger key generation
    Err("Credential Manager not implemented yet".to_string())
}

fn store_app_key_in_credential_manager(key: &str) -> Result<(), String> {
    // TODO: Implement Windows Credential Manager integration
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_random_key() {
        let key1 = generate_random_key();
        let key2 = generate_random_key();

        assert_eq!(key1.len(), 64);
        assert_eq!(key2.len(), 64);
        // Keys should be different (very unlikely to be the same)
        assert_ne!(key1, key2);
    }

    #[tokio::test]
    async fn test_validate_bearer_token_hook_key_valid() {
        let keys = AuthKeys::new("test-hook-key".to_string());

        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer test-hook-key".parse().unwrap());

        let result = validate_bearer_token(&headers, &keys, KeyScope::Hook).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_validate_bearer_token_hook_key_invalid() {
        let keys = AuthKeys::new("test-hook-key".to_string());

        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer wrong-key".parse().unwrap());

        let result = validate_bearer_token(&headers, &keys, KeyScope::Hook).await;
        assert_eq!(result, Err(StatusCode::UNAUTHORIZED));
    }

    #[tokio::test]
    async fn test_validate_bearer_token_missing_header() {
        let keys = AuthKeys::new("test-hook-key".to_string());
        let headers = HeaderMap::new();

        let result = validate_bearer_token(&headers, &keys, KeyScope::Hook).await;
        assert_eq!(result, Err(StatusCode::UNAUTHORIZED));
    }
}
