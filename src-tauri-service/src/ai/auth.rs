use axum::http::StatusCode;
use axum::http::HeaderMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use super::keystore::KeyStore;

const HOOK_KEY_NAME: &str = "ai-hook-key";
const APP_KEY_NAME: &str = "ai-app-key";
const KEY_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
/// Uma chave que não bate relê o cofre, no máximo uma vez neste intervalo: o app
/// cria chaves novas ao conectar de novo.
const MISMATCH_REFRESH_INTERVAL: Duration = Duration::from_secs(1);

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
    let (key_name, cached) = match required_scope {
        KeyScope::Hook => (HOOK_KEY_NAME, &keys.hook_key),
        KeyScope::App => (APP_KEY_NAME, &keys.app_key),
    };
    check_key(keys, key_name, cached, token.as_bytes()).await
}

async fn check_key(
    keys: &AuthKeys,
    key_name: &str,
    cached: &Arc<Mutex<CachedKey>>,
    token: &[u8],
) -> Result<(), StatusCode> {
    let mut cache = cached.lock().await;

    if let Some(ref value) = cache.value {
        let age = cache.last_refresh.elapsed();
        if age < KEY_REFRESH_INTERVAL {
            if constant_time_compare(token, value.as_bytes()) {
                return Ok(());
            }
            if age < MISMATCH_REFRESH_INTERVAL {
                return Err(StatusCode::UNAUTHORIZED);
            }
        }
    }

    // Refresh from keystore; a deleted key is forgotten
    cache.value = keys.keystore.get_key(key_name).ok();
    cache.last_refresh = Instant::now();
    match cache.value {
        // Compare tokens in constant time
        Some(ref value) if constant_time_compare(token, value.as_bytes()) => Ok(()),
        _ => Err(StatusCode::UNAUTHORIZED),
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

    #[tokio::test]
    async fn a_replaced_key_is_picked_up_without_waiting_for_the_cache() {
        let keystore = Arc::new(InMemoryKeyStore::new());
        keystore.set_key(HOOK_KEY_NAME, "old-key").unwrap();
        let keys = AuthKeys::new(keystore.clone());
        let header = |key: &str| {
            let mut headers = HeaderMap::new();
            headers.insert("authorization", format!("Bearer {key}").parse().unwrap());
            headers
        };
        assert!(validate_bearer_token(&header("old-key"), &keys, KeyScope::Hook).await.is_ok());

        keystore.set_key(HOOK_KEY_NAME, "new-key").unwrap();
        tokio::time::sleep(MISMATCH_REFRESH_INTERVAL).await;

        assert!(validate_bearer_token(&header("new-key"), &keys, KeyScope::Hook).await.is_ok());
        assert!(validate_bearer_token(&header("old-key"), &keys, KeyScope::Hook).await.is_err());
    }
}
