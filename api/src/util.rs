//! Small helpers shared across modules.

use std::fmt::Write as _;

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
    }

    #[test]
    fn random_hex_is_fresh() {
        let a = random_hex(32).unwrap();
        let b = random_hex(32).unwrap();
        assert!(is_lower_hex(&a, 64));
        assert_ne!(a, b);
    }
}
