//! Secret files (AGENTS.md rule 7).
//!
//! Secrets never appear in the config or the repo: the config names files that only the
//! `portfolio` service user can read. The API refuses to start if a secret file can be
//! read by anyone else, so a `chmod` mistake is caught at once instead of leaking quietly.
//! Errors name the file but never print its contents, and neither does `Debug`.

use std::fmt;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::util::from_hex;

const MAX_SECRET_BYTES: u64 = 4096;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("cannot read secret file {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "secret file {path} has mode {mode:03o}; it must be readable by its owner only \
         (chmod 600)"
    )]
    Permissions { path: PathBuf, mode: u32 },
    #[error("secret file {path} is invalid: {reason}")]
    Invalid { path: PathBuf, reason: &'static str },
}

/// A secret value. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

/// Read a secret file: a regular file, mode 0600 or stricter, not empty. Surrounding
/// whitespace (such as a trailing newline) is dropped.
pub fn read_secret(path: &Path) -> Result<Secret, SecretError> {
    let read_err = |source| SecretError::Read {
        path: path.to_owned(),
        source,
    };
    let invalid = |reason| SecretError::Invalid {
        path: path.to_owned(),
        reason,
    };
    // Check the permissions of the file actually opened, not of whatever the path
    // pointed to a moment earlier.
    let file = std::fs::File::open(path).map_err(read_err)?;
    let meta = file.metadata().map_err(read_err)?;
    if !meta.is_file() {
        return Err(invalid("not a regular file"));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(SecretError::Permissions {
            path: path.to_owned(),
            mode,
        });
    }
    if meta.len() > MAX_SECRET_BYTES {
        return Err(invalid("larger than 4 KiB"));
    }
    let mut text = String::new();
    file.take(MAX_SECRET_BYTES)
        .read_to_string(&mut text)
        .map_err(read_err)?;
    let value = text.trim();
    if value.is_empty() {
        return Err(invalid("empty"));
    }
    Ok(Secret(value.as_bytes().to_vec()))
}

/// The Turnstile secret key: letters, digits, `-` and `_`.
pub fn read_turnstile_secret(path: &Path) -> Result<Secret, SecretError> {
    let secret = read_secret(path)?;
    let ok = (20..=200).contains(&secret.0.len())
        && secret
            .0
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if !ok {
        return Err(SecretError::Invalid {
            path: path.to_owned(),
            reason: "not a Turnstile secret key",
        });
    }
    Ok(secret)
}

/// A key for keyed hashes: at least 32 random bytes, written as lowercase hex
/// (`openssl rand -hex 32`). Returns the decoded bytes.
pub fn read_hex_key(path: &Path) -> Result<Secret, SecretError> {
    let secret = read_secret(path)?;
    let bytes = std::str::from_utf8(&secret.0)
        .ok()
        .and_then(from_hex)
        .filter(|b| b.len() >= 32)
        .ok_or_else(|| SecretError::Invalid {
            path: path.to_owned(),
            reason: "must be at least 64 lowercase hex characters (openssl rand -hex 32)",
        })?;
    Ok(Secret(bytes))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn write_secret(dir: &Path, name: &str, value: &str, mode: u32) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, value).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    #[test]
    fn reads_an_owner_only_file_and_trims_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_secret(dir.path(), "s", "  hunter2-hunter2\n", 0o600);
        assert_eq!(read_secret(&path).unwrap().expose(), b"hunter2-hunter2");
        let path = write_secret(dir.path(), "r", "x", 0o400);
        read_secret(&path).unwrap();
    }

    #[test]
    fn refuses_files_others_can_read() {
        let dir = tempfile::tempdir().unwrap();
        for mode in [0o644, 0o640, 0o604, 0o660, 0o666, 0o610] {
            let path = write_secret(dir.path(), "s", "value", mode);
            let err = read_secret(&path).unwrap_err();
            assert!(matches!(err, SecretError::Permissions { .. }), "{mode:o}");
            assert!(err.to_string().contains("chmod 600"));
        }
    }

    #[test]
    fn refuses_empty_missing_or_odd_files_without_echoing_them() {
        let dir = tempfile::tempdir().unwrap();
        let empty = write_secret(dir.path(), "e", " \n", 0o600);
        assert!(matches!(
            read_secret(&empty),
            Err(SecretError::Invalid { .. })
        ));
        assert!(matches!(
            read_secret(&dir.path().join("missing")),
            Err(SecretError::Read { .. })
        ));
        assert!(read_secret(dir.path()).is_err(), "a directory");

        let short = write_secret(dir.path(), "k", "abcd", 0o600);
        let err = read_hex_key(&short).unwrap_err().to_string();
        assert!(!err.contains("abcd"), "{err}");
        let bad = write_secret(dir.path(), "t", "not a key; has spaces", 0o600);
        let err = read_turnstile_secret(&bad).unwrap_err().to_string();
        assert!(!err.contains("spaces"), "{err}");
    }

    #[test]
    fn hex_keys_decode_and_debug_hides_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_secret(dir.path(), "k", &"ab".repeat(32), 0o600);
        let key = read_hex_key(&path).unwrap();
        assert_eq!(key.expose(), [0xab; 32]);
        assert_eq!(format!("{key:?}"), "Secret(<redacted>)");

        let path = write_secret(
            dir.path(),
            "t",
            "1x0000000000000000000000000000000AA",
            0o600,
        );
        read_turnstile_secret(&path).unwrap();
    }
}
