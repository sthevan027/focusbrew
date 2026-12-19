use getrandom::getrandom;
use sha2::{Sha256, Digest};

/// Generate a random UUID using getrandom
pub fn generate_uuid() -> String {
    let mut bytes = [0u8; 16];
    getrandom(&mut bytes).expect("Failed to generate random bytes for UUID");

    // Format as UUID (8-4-4-4-12)
    let time_low = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let time_mid = u16::from_be_bytes([bytes[4], bytes[5]]);
    let time_hi_version = u16::from_be_bytes([bytes[6], bytes[7]]);
    let clock_seq = u16::from_be_bytes([bytes[8], bytes[9]]);
    let node = u64::from_be_bytes([0, 0, bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]]);

    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        time_low, time_mid, time_hi_version, clock_seq, node
    )
}

/// Generate a random 32-byte hex string
pub fn generate_random_key() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom(&mut bytes).map_err(|e| format!("Failed to generate random bytes: {e}"))?;
    Ok(hex::encode(bytes))
}

/// Hash a request using SHA256 (for secure comparison)
pub fn hash_request(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_uuid() {
        let uuid1 = generate_uuid();
        let uuid2 = generate_uuid();

        // Check format (8-4-4-4-12)
        assert_eq!(uuid1.len(), 36);
        assert_eq!(uuid1.matches('-').count(), 4);

        // UUIDs should be different
        assert_ne!(uuid1, uuid2);
    }

    #[test]
    fn test_generate_random_key() {
        let key1 = generate_random_key().unwrap();
        let key2 = generate_random_key().unwrap();

        // 32 bytes = 64 hex chars
        assert_eq!(key1.len(), 64);
        assert_eq!(key2.len(), 64);

        // Keys should be different
        assert_ne!(key1, key2);
    }

    #[test]
    fn test_hash_request() {
        let hash1 = hash_request("test");
        let hash2 = hash_request("test");
        let hash3 = hash_request("different");

        // Same input should produce same hash
        assert_eq!(hash1, hash2);

        // Different input should produce different hash
        assert_ne!(hash1, hash3);

        // SHA256 produces 64 hex chars
        assert_eq!(hash1.len(), 64);
    }
}
