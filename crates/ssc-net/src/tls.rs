//! TLS 1.3 transport (rustls with the `ring` provider).
//!
//! The host presents its self-signed identity; the viewer trusts it by pinning a
//! SHA-256 certificate fingerprint (TOFU: the first successful handshake records
//! the fingerprint, later handshakes must match — `ARCHITECTURE.md` §7).
//! TLS 1.2 is disabled at the config level and rejected by the verifier.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as RustlsError, ServerConfig, SignatureScheme,
};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{
    client::TlsStream as ClientTlsStream, server::TlsStream as ServerTlsStream, TlsAcceptor,
    TlsConnector,
};

use crate::cert::{self, CertError, HostIdentity};

/// Host-side TLS stream over TCP (re-exported so binaries need no rustls dep).
pub type HostStream = ServerTlsStream<TcpStream>;
/// Viewer-side TLS stream over TCP.
pub type ViewerStream = ClientTlsStream<TcpStream>;
/// Shared host-side TLS configuration.
pub type TlsServerConfig = Arc<ServerConfig>;
/// Shared viewer-side TLS configuration.
pub type ClientTlsConfig = Arc<ClientConfig>;

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("identity error: {0}")]
    Cert(#[from] CertError),
    #[error("TLS configuration error: {0}")]
    Config(#[from] RustlsError),
    #[error("stored identity has no private key")]
    MissingKey,
    #[error("invalid server name for TLS: {0}")]
    InvalidServerName(String),
}

// ring is chosen deliberately: it builds without cmake/NASM (aws-lc-rs does not on
// this Windows toolchain). Post-quantum key exchange is out of MVP scope (ADR-016).
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Host-side TLS configuration presenting `identity`, TLS 1.3 only.
pub fn server_config(identity: &HostIdentity) -> Result<Arc<ServerConfig>, TlsError> {
    let mut cert_reader = identity.cert_pem.as_bytes();
    let certs: Vec<CertificateDer<'static>> =
        rustls_pemfile::certs(&mut cert_reader).collect::<Result<_, _>>()?;
    if certs.is_empty() {
        return Err(CertError::EmptyCertificate.into());
    }
    let key = rustls_pemfile::private_key(&mut identity.key_pem.as_bytes())?
        .ok_or(TlsError::MissingKey)?;
    let config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    Ok(Arc::new(config))
}

/// Viewer-side trust policy.
pub enum PinPolicy {
    /// Reject any certificate whose full SHA-256 hex differs from the pin.
    Pinned(String),
    /// TOFU: accept and record the first fingerprint; reject anything else later.
    TrustOnFirstUse(Arc<Mutex<Option<String>>>),
}

impl std::fmt::Debug for PinPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pinned(_) => f.write_str("PinPolicy::Pinned(<redacted>)"),
            Self::TrustOnFirstUse(_) => f.write_str("PinPolicy::TrustOnFirstUse(..)"),
        }
    }
}

/// Viewer-side TLS configuration, TLS 1.3 only, verifying against `policy`.
pub fn client_config(policy: PinPolicy) -> Result<ClientTlsConfig, TlsError> {
    let verifier = FingerprintVerifier { policy };
    let config = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

#[derive(Debug)]
struct FingerprintVerifier {
    policy: PinPolicy,
}

impl ServerCertVerifier for FingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        let presented = cert::fingerprint_der(end_entity.as_ref());
        match &self.policy {
            PinPolicy::Pinned(pin) => {
                if crate::constant_time_eq(pin.as_bytes(), presented.as_bytes()) {
                    Ok(ServerCertVerified::assertion())
                } else {
                    Err(RustlsError::General(
                        "certificate fingerprint does not match the pinned host identity".into(),
                    ))
                }
            }
            PinPolicy::TrustOnFirstUse(slot) => {
                let mut recorded = slot.lock().unwrap_or_else(PoisonError::into_inner);
                match recorded.as_ref() {
                    None => {
                        *recorded = Some(presented);
                        Ok(ServerCertVerified::assertion())
                    }
                    Some(known) => {
                        if crate::constant_time_eq(known.as_bytes(), presented.as_bytes()) {
                            Ok(ServerCertVerified::assertion())
                        } else {
                            Err(RustlsError::General(
                                "host identity changed since first use (fingerprint mismatch)"
                                    .into(),
                            ))
                        }
                    }
                }
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        Err(RustlsError::General("TLS 1.2 is not allowed".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Connects to `addr` and completes the viewer side of the TLS handshake.
pub async fn connect(
    addr: std::net::SocketAddr,
    config: Arc<ClientConfig>,
    server_name: &str,
) -> Result<ClientTlsStream<TcpStream>, TlsError> {
    connect_via(addr, None, config, server_name).await
}

/// Like [`connect`], but binds the client socket to `local` first. The bind
/// address must share the destination's address family.
pub async fn connect_via(
    addr: std::net::SocketAddr,
    local: Option<std::net::IpAddr>,
    config: Arc<ClientConfig>,
    server_name: &str,
) -> Result<ClientTlsStream<TcpStream>, TlsError> {
    let name = ServerName::try_from(server_name.to_owned())
        .map_err(|_| TlsError::InvalidServerName(server_name.to_owned()))?;
    let tcp = match local {
        None => {
            let tcp = TcpStream::connect(addr).await?;
            tcp.set_nodelay(true)?;
            tcp
        }
        Some(ip) => {
            let socket = if addr.is_ipv4() {
                tokio::net::TcpSocket::new_v4()?
            } else {
                tokio::net::TcpSocket::new_v6()?
            };
            let bind_ip = match (ip, addr.is_ipv4()) {
                (std::net::IpAddr::V4(v4), true) => std::net::IpAddr::V4(v4),
                (std::net::IpAddr::V6(v6), false) => std::net::IpAddr::V6(v6),
                _ => {
                    return Err(TlsError::Io(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "local bind address does not match the destination address family",
                    )))
                }
            };
            socket.bind(std::net::SocketAddr::new(bind_ip, 0))?;
            let tcp = socket.connect(addr).await?;
            tcp.set_nodelay(true)?;
            tcp
        }
    };
    Ok(TlsConnector::from(config).connect(name, tcp).await?)
}

/// Waits for one inbound connection and completes the host side of the handshake.
pub async fn accept(
    listener: &TcpListener,
    config: Arc<ServerConfig>,
) -> Result<ServerTlsStream<TcpStream>, TlsError> {
    let (stream, _peer) = accept_with_peer(listener, config).await?;
    Ok(stream)
}

/// Like [`accept`], but also reports the peer address (lockout is per source IP).
pub async fn accept_with_peer(
    listener: &TcpListener,
    config: Arc<ServerConfig>,
) -> Result<(ServerTlsStream<TcpStream>, std::net::SocketAddr), TlsError> {
    let (tcp, peer) = listener.accept().await?;
    tcp.set_nodelay(true)?;
    let stream = TlsAcceptor::from(config).accept(tcp).await?;
    Ok((stream, peer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> HostIdentity {
        cert::generate().expect("identity")
    }

    #[tokio::test]
    async fn handshake_succeeds_and_tofu_records_fingerprint() {
        let host = identity();
        let server_cfg = server_config(&host).expect("server config");
        let tofu = Arc::new(Mutex::new(None));
        let client_cfg =
            client_config(PinPolicy::TrustOnFirstUse(Arc::clone(&tofu))).expect("client config");

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = tokio::spawn(async move {
            let mut stream = accept(&listener, server_cfg).await.expect("tls accept");
            use tokio::io::AsyncWriteExt;
            stream.write_all(b"ok").await.expect("write");
        });

        let mut stream = connect(addr, client_cfg, "ssc-host")
            .await
            .expect("tls connect");
        assert_eq!(
            stream.get_ref().1.protocol_version(),
            Some(rustls::ProtocolVersion::TLSv1_3),
            "handshake must negotiate TLS 1.3"
        );
        use tokio::io::AsyncReadExt;
        let mut buf = [0u8; 2];
        stream.read_exact(&mut buf).await.expect("read");
        assert_eq!(&buf, b"ok");
        server.await.expect("server task");

        let expected = cert::cert_fingerprint_hex(&host.cert_pem).expect("fingerprint");
        let recorded = tofu.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(recorded.as_deref(), Some(expected.as_str()));
    }

    #[tokio::test]
    async fn pinned_mismatch_is_rejected() {
        let host = identity();
        let server_cfg = server_config(&host).expect("server config");
        let wrong_pin = "00".repeat(32);
        let client_cfg = client_config(PinPolicy::Pinned(wrong_pin)).expect("client config");

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = tokio::spawn(async move {
            let _ = accept(&listener, server_cfg).await;
        });

        let result = connect(addr, client_cfg, "ssc-host").await;
        assert!(
            result.is_err(),
            "handshake must fail on fingerprint mismatch"
        );
        let _ = server.await;
    }
}
