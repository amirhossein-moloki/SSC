//! Host TLS identity: a self-signed certificate and key generated on first run
//! and stored in the app-data directory (`ARCHITECTURE.md` §7). The fingerprint
//! shown to users is the first 8 hex chars of SHA-256 over the DER certificate
//! (`SPEC.md` FR-H1); TOFU pinning uses the full 64-char value.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub const CERT_FILE: &str = "cert.pem";
pub const KEY_FILE: &str = "key.pem";

#[derive(Debug, thiserror::Error)]
pub enum CertError {
    #[error("identity I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("identity generation failed: {0}")]
    Generate(#[from] rcgen::Error),
    #[error("stored certificate PEM contains no certificate")]
    EmptyCertificate,
    #[error("stored identity is incomplete (certificate or key missing)")]
    Corrupt,
}

#[derive(Clone, Debug)]
pub struct HostIdentity {
    pub cert_pem: String,
    pub key_pem: String,
}

/// Loads the host identity from `dir` or creates and persists a new one.
pub fn load_or_create(dir: &Path) -> Result<HostIdentity, CertError> {
    let cert_path = dir.join(CERT_FILE);
    let key_path = dir.join(KEY_FILE);
    match (cert_path.is_file(), key_path.is_file()) {
        (true, true) => Ok(HostIdentity {
            cert_pem: fs::read_to_string(cert_path)?,
            key_pem: fs::read_to_string(key_path)?,
        }),
        (false, false) => {
            let identity = generate()?;
            fs::create_dir_all(dir)?;
            write_key(&key_path, &identity.key_pem)?;
            fs::write(&cert_path, identity.cert_pem.as_bytes())?;
            Ok(identity)
        }
        _ => Err(CertError::Corrupt),
    }
}

/// Generates a fresh self-signed identity (CN / SAN `ssc-host`).
pub fn generate() -> Result<HostIdentity, CertError> {
    let certified = rcgen::generate_simple_self_signed(vec!["ssc-host".to_owned()])?;
    Ok(HostIdentity {
        cert_pem: certified.cert.pem(),
        key_pem: certified.key_pair.serialize_pem(),
    })
}

/// Full SHA-256 of a DER certificate as 64 uppercase hex chars (TOFU pin).
#[must_use]
pub fn fingerprint_der(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    digest
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<String>()
}

/// Full SHA-256 of the PEM certificate as 64 uppercase hex chars (TOFU pin).
pub fn cert_fingerprint_hex(cert_pem: &str) -> Result<String, CertError> {
    let mut reader = cert_pem.as_bytes();
    let der = rustls_pemfile::certs(&mut reader)
        .next()
        .ok_or(CertError::EmptyCertificate)??;
    Ok(fingerprint_der(der.as_ref()))
}

/// 8-char fingerprint for user display (`SPEC.md` FR-H1).
pub fn cert_fingerprint_short(cert_pem: &str) -> Result<String, CertError> {
    let full = cert_fingerprint_hex(cert_pem)?;
    Ok(full[..8].to_owned())
}

/// Resolves the conventional identity directory for a given app-data root.
#[must_use]
pub fn identity_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("ssc").join("certs")
}

#[cfg(unix)]
fn write_key(path: &Path, pem: &str) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(pem.as_bytes())
}

#[cfg(not(unix))]
fn write_key(path: &Path, pem: &str) -> io::Result<()> {
    fs::write(path, pem)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ssc-net-test-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn generates_and_reloads_identity() {
        let tmp = TempDir::new("reload");
        let first = load_or_create(tmp.0.as_path()).expect("create identity");
        assert!(first.cert_pem.contains("BEGIN CERTIFICATE"));
        assert!(first.key_pem.contains("PRIVATE KEY"));
        let second = load_or_create(tmp.0.as_path()).expect("reload identity");
        assert_eq!(first.cert_pem, second.cert_pem);
        assert_eq!(first.key_pem, second.key_pem);
    }

    #[test]
    fn incomplete_identity_is_an_error() {
        let tmp = TempDir::new("incomplete");
        fs::write(tmp.0.join(CERT_FILE), "x").expect("write cert");
        match load_or_create(tmp.0.as_path()) {
            Err(CertError::Corrupt) => {}
            other => panic!("expected Corrupt, got {other:?}"),
        }
    }

    #[test]
    fn fingerprint_is_sha256_hex_and_short_is_8_chars() {
        let identity = generate().expect("generate");
        let full = cert_fingerprint_hex(&identity.cert_pem).expect("fingerprint");
        assert_eq!(full.len(), 64);
        assert!(full
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_lowercase()));
        let short = cert_fingerprint_short(&identity.cert_pem).expect("short");
        assert_eq!(short, full[..8]);
    }

    #[cfg(unix)]
    #[test]
    fn key_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = TempDir::new("perms");
        load_or_create(tmp.0.as_path()).expect("create identity");
        let mode = fs::metadata(tmp.0.join(KEY_FILE))
            .expect("key metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}
