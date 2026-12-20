//! eDEX Link transport core, shared by `edex-linkd`, `fake-phone` and the relay clients:
//!
//! - [`Identity`]: the device key (ECDSA P-256) in a self-signed certificate, and its `fp`.
//! - Pinned mutual TLS 1.3 ([`server_config`], [`client_config`]): peers are accepted by
//!   fingerprint only (PROTOCOL.md §3).
//! - [`FramedStream`]: PROTOCOL.md §4 frames over any async byte stream (TCP, RFCOMM, relay tunnel).

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use link_proto::frame::{Decoder, Frame};
use link_proto::{Envelope, ALPN};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("certificate: {0}")]
    Cert(String),
    #[error("tls: {0}")]
    Tls(#[from] rustls::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol: {0}")]
    Proto(#[from] link_proto::Error),
    #[error("link closed")]
    Closed,
}

pub type Result<T> = std::result::Result<T, Error>;

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// This device's key and certificate.
#[derive(Clone)]
pub struct Identity {
    pub cert_der: Vec<u8>,
    /// PKCS#8 DER of the P-256 key.
    pub key_der: Vec<u8>,
    pub fp: String,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("fp", &self.fp)
            .finish_non_exhaustive()
    }
}

impl Identity {
    /// A new P-256 key in a self-signed certificate (subject `name`; validity isn't checked).
    pub fn generate(name: &str) -> Result<Identity> {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .map_err(|e| Error::Cert(e.to_string()))?;
        Self::from_key(name, key)
    }

    /// Rebuild from a stored PKCS#8 key (the certificate is re-made; only the key is pinned).
    pub fn from_pkcs8(name: &str, key_der: &[u8]) -> Result<Identity> {
        let key = rcgen::KeyPair::try_from(key_der).map_err(|e| Error::Cert(e.to_string()))?;
        Self::from_key(name, key)
    }

    fn from_key(name: &str, key: rcgen::KeyPair) -> Result<Identity> {
        let mut params =
            rcgen::CertificateParams::new(vec![]).map_err(|e| Error::Cert(e.to_string()))?;
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        let cert = params
            .self_signed(&key)
            .map_err(|e| Error::Cert(e.to_string()))?;
        Ok(Identity {
            fp: link_proto::pairing::fingerprint(&key.public_key_der()),
            cert_der: cert.der().to_vec(),
            key_der: key.serialize_der(),
        })
    }

    /// ECDSA P-256 / SHA-256 signature (DER) over `msg` with the device key (relay auth, §10.1).
    pub fn sign(&self, msg: &[u8]) -> Result<Vec<u8>> {
        use aws_lc_rs::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &self.key_der)
            .map_err(|e| Error::Cert(format!("key: {e}")))?;
        let sig = kp
            .sign(&aws_lc_rs::rand::SystemRandom::new(), msg)
            .map_err(|e| Error::Cert(format!("sign: {e}")))?;
        Ok(sig.as_ref().to_vec())
    }

    fn cert_chain(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.cert_der.clone())]
    }

    fn key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_der.clone()))
    }
}

/// `fp` of a peer certificate (SHA-256 of its SubjectPublicKeyInfo DER).
pub fn cert_fp(cert: &CertificateDer<'_>) -> Result<String> {
    let ee = webpki::EndEntityCert::try_from(cert).map_err(|e| Error::Cert(format!("{e:?}")))?;
    Ok(link_proto::pairing::fingerprint(
        ee.subject_public_key_info().as_ref(),
    ))
}

fn verify_tls13(
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
    rustls::crypto::verify_tls13_signature(
        message,
        cert,
        dss,
        &provider().signature_verification_algorithms,
    )
}

const SCHEMES: &[SignatureScheme] = &[SignatureScheme::ECDSA_NISTP256_SHA256];

/// Client side: accept only the laptop whose `fp` was pinned at pairing.
#[derive(Debug)]
struct PinnedServer(String);

impl ServerCertVerifier for PinnedServer {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        match cert_fp(end_entity) {
            Ok(fp) if fp == self.0 => Ok(ServerCertVerified::assertion()),
            _ => Err(rustls::Error::General(
                "laptop fingerprint does not match the pairing".into(),
            )),
        }
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not allowed".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        SCHEMES.to_vec()
    }
}

/// Which client fingerprints the laptop accepts right now (paired phones; anyone while a pairing
/// window is open).
pub type ClientPolicy = Arc<dyn Fn(&str) -> bool + Send + Sync>;

struct PinnedClients(ClientPolicy);

impl std::fmt::Debug for PinnedClients {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PinnedClients")
    }
}

impl ClientCertVerifier for PinnedClients {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        match cert_fp(end_entity) {
            Ok(fp) if (self.0)(&fp) => Ok(ClientCertVerified::assertion()),
            Ok(_) => Err(rustls::Error::General("unknown device".into())),
            Err(e) => Err(rustls::Error::General(e.to_string())),
        }
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not allowed".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        SCHEMES.to_vec()
    }
}

/// The laptop's TLS server config.
pub fn server_config(id: &Identity, accept: ClientPolicy) -> Result<Arc<rustls::ServerConfig>> {
    let mut c = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(PinnedClients(accept)))
        .with_single_cert(id.cert_chain(), id.key())?;
    c.alpn_protocols = vec![ALPN.as_bytes().to_vec()];
    Ok(Arc::new(c))
}

/// The phone's (or fake phone's) TLS client config, pinned to `laptop_fp`.
pub fn client_config(id: &Identity, laptop_fp: &str) -> Result<Arc<rustls::ClientConfig>> {
    let mut c = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedServer(laptop_fp.to_string())))
        .with_client_auth_cert(id.cert_chain(), id.key())?;
    c.alpn_protocols = vec![ALPN.as_bytes().to_vec()];
    Ok(Arc::new(c))
}

/// TLS-accept on any stream; returns the stream and the client's `fp`.
pub async fn accept<S: AsyncRead + AsyncWrite + Unpin>(
    cfg: Arc<rustls::ServerConfig>,
    io: S,
) -> Result<(tokio_rustls::server::TlsStream<S>, String)> {
    let tls = tokio_rustls::TlsAcceptor::from(cfg).accept(io).await?;
    let fp = {
        let (_, conn) = tls.get_ref();
        let cert = conn
            .peer_certificates()
            .and_then(|c| c.first())
            .ok_or(Error::Cert("no client certificate".into()))?;
        cert_fp(cert)?
    };
    Ok((tls, fp))
}

/// TLS-connect on any stream (the server name is irrelevant: pinning decides).
pub async fn connect<S: AsyncRead + AsyncWrite + Unpin>(
    cfg: Arc<rustls::ClientConfig>,
    io: S,
) -> Result<tokio_rustls::client::TlsStream<S>> {
    let name = ServerName::try_from("edexlink.invalid").expect("static name");
    Ok(tokio_rustls::TlsConnector::from(cfg)
        .connect(name, io)
        .await?)
}

/// PROTOCOL.md §4 frames over a byte stream.
pub struct FramedStream<S> {
    io: S,
    dec: Decoder,
    buf: Vec<u8>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> FramedStream<S> {
    pub fn new(io: S) -> Self {
        Self {
            io,
            dec: Decoder::default(),
            buf: vec![0; 64 * 1024],
        }
    }

    pub async fn send_frame(&mut self, f: &Frame) -> Result<()> {
        self.io.write_all(&f.encode()?).await?;
        self.io.flush().await?;
        Ok(())
    }

    pub async fn send(&mut self, env: &Envelope) -> Result<()> {
        self.send_frame(&Frame::Json(env.to_json())).await
    }

    pub async fn send_json(&mut self, json: String) -> Result<()> {
        self.send_frame(&Frame::Json(json)).await
    }

    /// The next frame; `Error::Closed` at end of stream.
    pub async fn recv(&mut self) -> Result<Frame> {
        loop {
            if let Some(f) = self.dec.next_frame()? {
                return Ok(f);
            }
            let n = self.io.read(&mut self.buf).await?;
            if n == 0 {
                return Err(Error::Closed);
            }
            self.dec.push(&self.buf[..n]);
        }
    }

    /// The next JSON envelope (binary frames are returned as errors to callers that don't expect them).
    pub async fn recv_envelope(&mut self) -> Result<Envelope> {
        match self.recv().await? {
            Frame::Json(t) => Ok(Envelope::parse(&t)?),
            Frame::Binary { .. } => Err(Error::Proto(link_proto::Error::Value(
                "unexpected binary frame".into(),
            ))),
        }
    }

    pub fn get_ref(&self) -> &S {
        &self.io
    }

    pub fn into_inner(self) -> S {
        self.io
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use link_proto::{Message, Ping};

    #[tokio::test]
    async fn pinned_mutual_tls_and_frames() {
        let laptop = Identity::generate("laptop").unwrap();
        let phone = Identity::generate("phone").unwrap();
        let phone_fp = phone.fp.clone();
        let accept_fp = phone_fp.clone();
        let scfg = server_config(&laptop, Arc::new(move |fp| fp == accept_fp)).unwrap();
        let ccfg = client_config(&phone, &laptop.fp).unwrap();
        let (a, b) = tokio::io::duplex(1 << 16);
        let server = tokio::spawn(async move {
            let (tls, fp) = accept(scfg, a).await.unwrap();
            assert_eq!(fp, phone_fp);
            let mut f = FramedStream::new(tls);
            let e = f.recv_envelope().await.unwrap();
            f.send(&Envelope::new(
                0,
                None,
                Message::Pong(Ping {
                    n: match e.msg {
                        Message::Ping(p) => p.n,
                        _ => 0,
                    },
                }),
            ))
            .await
            .unwrap();
        });
        let tls = connect(ccfg, b).await.unwrap();
        assert_eq!(tls.get_ref().1.alpn_protocol(), Some(ALPN.as_bytes()));
        let mut f = FramedStream::new(tls);
        f.send(&Envelope::new(0, None, Message::Ping(Ping { n: 42 })))
            .await
            .unwrap();
        assert_eq!(
            f.recv_envelope().await.unwrap().msg,
            Message::Pong(Ping { n: 42 })
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn wrong_pin_and_unknown_client_are_refused() {
        let laptop = Identity::generate("laptop").unwrap();
        let other = Identity::generate("other").unwrap();
        let phone = Identity::generate("phone").unwrap();
        // Phone pins a different laptop.
        let scfg = server_config(&laptop, Arc::new(|_| true)).unwrap();
        let (a, b) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let _ = accept(scfg, a).await;
        });
        assert!(connect(client_config(&phone, &other.fp).unwrap(), b)
            .await
            .is_err());
        // Laptop doesn't know the phone.
        let scfg = server_config(&laptop, Arc::new(|_| false)).unwrap();
        let (a, b) = tokio::io::duplex(1 << 16);
        let s = tokio::spawn(async move { accept(scfg, a).await.map(|_| ()) });
        let c = connect(client_config(&phone, &laptop.fp).unwrap(), b).await;
        let server_result = s.await.unwrap();
        assert!(server_result.is_err() || c.is_err());
    }

    #[test]
    fn identity_round_trip() {
        let id = Identity::generate("x").unwrap();
        let again = Identity::from_pkcs8("x", &id.key_der).unwrap();
        assert_eq!(id.fp, again.fp);
        assert_eq!(
            cert_fp(&CertificateDer::from(id.cert_der.clone())).unwrap(),
            id.fp
        );
    }
}
