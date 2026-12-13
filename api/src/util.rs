//! Small helpers shared across modules.

use std::fmt::Write as _;
use std::sync::Once;

use hmac::{KeyInit, Mac};

pub type HmacSha256 = hmac::Hmac<sha2::Sha256>;

/// rustls needs a crypto provider before any HTTP client is built, even one that only
/// talks plain http (Ollama). This crate uses ring: its licences are on the cargo-deny
/// allowlist, and aws-lc's are not.
///
/// rustls 0.23.48 deprecated ring's provider because it has no post-quantum key exchange.
/// That is accepted here: the only TLS peer is Turnstile's siteverify endpoint, and what
/// crosses it (the rotatable Turnstile secret and one-time tokens) is not worth recording
/// now to decrypt years later. Revisit if rustls drops ring.
pub fn install_crypto_provider() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Err means another provider is already installed, which is fine too.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Lowercase hex encoding.
pub fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// `n` bytes from the OS random source, hex encoded (2n characters).
pub fn random_hex(n: usize) -> Result<String, getrandom::Error> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf)?;
    Ok(to_hex(&buf))
}

/// Decode lowercase hex. `None` for odd lengths or other characters.
pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    s.as_bytes()
        .chunks(2)
        .map(|pair| Some(nibble(pair[0])? << 4 | nibble(pair[1])?))
        .collect()
}

/// A new HMAC-SHA256 instance. HMAC takes keys of any length.
pub fn hmac(key: &[u8]) -> HmacSha256 {
    <HmacSha256 as KeyInit>::new_from_slice(key).expect("HMAC accepts keys of any length")
}

/// HMAC-SHA256 over the concatenation of `parts`.
pub fn hmac_parts(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = hmac(key);
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// Seconds since the Unix epoch, by the wall clock.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// True if `s` is exactly `len` lowercase hex characters.
pub fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        assert_eq!(to_hex(&[0x00, 0x0f, 0xab, 0xff]), "000fabff");
        assert!(is_lower_hex("000fabff", 8));
        assert!(!is_lower_hex("000FABFF", 8));
        assert!(!is_lower_hex("000fab", 8));
        assert_eq!(from_hex("000fabff").unwrap(), [0x00, 0x0f, 0xab, 0xff]);
        assert_eq!(from_hex("0"), None);
        assert_eq!(from_hex("0g"), None);
        assert_eq!(from_hex("0A"), None);
    }

    #[test]
    fn hmac_matches_rfc_4231_case_2() {
        let mac = hmac_parts(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(
            to_hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn random_hex_is_fresh() {
        let a = random_hex(32).unwrap();
        let b = random_hex(32).unwrap();
        assert!(is_lower_hex(&a, 64));
        assert_ne!(a, b);
    }
}
