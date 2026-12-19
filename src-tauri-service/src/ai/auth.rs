use axum::http::StatusCode;
use axum::http::HeaderMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use super::keystore::KeyStore;

const HOOK_KEY_NAME: &str = "ai-hook-key";
const APP_KEY_NAME: &str = "ai-app-key";
const KEY_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct AuthKeys {
    keystore: Arc<dyn KeyStore>,
    hook_key: Arc<Mutex<CachedKey>>,
    app_key: Arc<Mutex<CachedKey>>,
}

struct CachedKey {
    value: Option<String>,
    last_refresh: Instant,
}

impl AuthKeys {
    pub fn new(keystore: Arc<dyn KeyStore>) -> Self {
        AuthKeys {
            keystore,
            hook_key: Arc::new(Mutex::new(CachedKey {
                value: None,
                last_refresh: Instant::now(),
            })),
            app_key: Arc::new(Mutex::new(CachedKey {
                value: None,
                last_refresh: Instant::now(),
            })),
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

    // Get the key (either hook or app)
    let stored_key = match required_scope {
        KeyScope::Hook => get_or_refresh_key(keys, HOOK_KEY_NAME, &keys.hook_key).await?,
        KeyScope::App => get_or_refresh_key(keys, APP_KEY_NAME, &keys.app_key).await?,
    };

    // Compare tokens in constant time
    if constant_time_compare(token.as_bytes(), stored_key.as_bytes()) {
        Ok(())
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

async fn get_or_refresh_key(
    keys: &AuthKeys,
    key_name: &str,
    cached: &Arc<Mutex<CachedKey>>,
) -> Result<String, StatusCode> {
    let mut cache = cached.lock().await;

    // Check if cache is still valid
    if let Some(ref value) = cache.value {
        if cache.last_refresh.elapsed() < KEY_REFRESH_INTERVAL {
            return Ok(value.clone());
        }
    }

    // Refresh from keystore
    match keys.keystore.get_key(key_name) {
        Ok(value) => {
            cache.value = Some(value.clone());
            cache.last_refresh = Instant::now();
            Ok(value)
        }
        Err(_) => Err(StatusCode::UNAUTHORIZED),  // Key not found or not created
    }
}

fn constant_time_compare(a: &[u8], b: &[u8]) -> bool {
    // Simple constant-time comparison (XOR all bytes and check if result is 0)
    if a.len() != b.len() {
        return false;
    }

    let mut result = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        result |= x ^ y;
    }
    result == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::keystore::InMemoryKeyStore;

    #[test]
    fn test_constant_time_compare_equal() {
        let result = constant_time_compare(b"test", b"test");
        assert!(result);
    }

    #[test]
    fn test_constant_time_compare_different() {
        let result = constant_time_compare(b"test", b"wrong");
        assert!(!result);
    }

    #[test]
    fn test_constant_time_compare_different_length() {
        let result = constant_time_compare(b"test", b"testing");
        assert!(!result);
    }

    #[tokio::test]
    async fn test_validate_bearer_token_hook_key_valid() {
        let keystore = Arc::new(InMemoryKeyStore::new());
        keystore.set_key(HOOK_KEY_NAME, "test-hook-key").unwrap();

        let keys = AuthKeys::new(keystore);

        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer test-hook-key".parse().unwrap());

        let result = validate_bearer_token(&headers, &keys, KeyScope::Hook).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_validate_bearer_token_hook_key_invalid() {
        let keystore = Arc::new(InMemoryKeyStore::new());
        keystore.set_key(HOOK_KEY_NAME, "test-hook-key").unwrap();

        let keys = AuthKeys::new(keystore);

        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer wrong-key".parse().unwrap());

        let result = validate_bearer_token(&headers, &keys, KeyScope::Hook).await;
        assert_eq!(result, Err(StatusCode::UNAUTHORIZED));
    }

    #[tokio::test]
    async fn test_validate_bearer_token_missing_header() {
        let keystore = Arc::new(InMemoryKeyStore::new());
        let keys = AuthKeys::new(keystore);
        let headers = HeaderMap::new();

        let result = validate_bearer_token(&headers, &keys, KeyScope::Hook).await;
        assert_eq!(result, Err(StatusCode::UNAUTHORIZED));
    }

    #[tokio::test]
    async fn test_validate_bearer_token_app_key_missing() {
        let keystore = Arc::new(InMemoryKeyStore::new());
        let keys = AuthKeys::new(keystore);

        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer any-token".parse().unwrap());

        let result = validate_bearer_token(&headers, &keys, KeyScope::App).await;
        assert_eq!(result, Err(StatusCode::UNAUTHORIZED));
    }

    #[tokio::test]
    async fn test_key_caching() {
        let keystore = Arc::new(InMemoryKeyStore::new());
        keystore.set_key(HOOK_KEY_NAME, "test-hook-key").unwrap();

        let keys = AuthKeys::new(keystore);

        // First call should read from keystore
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer test-hook-key".parse().unwrap());
        let result1 = validate_bearer_token(&headers, &keys, KeyScope::Hook).await;
        assert!(result1.is_ok());

        // Second call should use cache
        let result2 = validate_bearer_token(&headers, &keys, KeyScope::Hook).await;
        assert!(result2.is_ok());
    }
}
