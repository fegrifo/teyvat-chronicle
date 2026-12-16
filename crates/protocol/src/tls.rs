use rcgen::{BasicConstraints, CertificateParams, DistinguishedName, IsCa, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::sync::Arc;
use tokio_rustls::TlsAcceptor;

use crate::ProtocolError;

/// Local CA + leaf TLS acceptor covering dispatch and login domains for proxy interception.
pub struct LocalTlsContext {
    pub acceptor: TlsAcceptor,
    pub ca_cert_pem: String,
}

/// Generate a self-signed local CA and a leaf certificate for all redirected dispatch hosts.
pub fn build_local_tls_context() -> Result<LocalTlsContext, ProtocolError> {
    let mut ca_params = CertificateParams::default();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let mut dn = DistinguishedName::new();
    dn.push(rcgen::DnType::CommonName, "Teyvat Chronicle Local CA");
    ca_params.distinguished_name = dn;

    let ca_key = KeyPair::generate().map_err(|e| ProtocolError::Tls(e.to_string()))?;
    let ca_cert = ca_params
        .self_signed(&ca_key)
        .map_err(|e| ProtocolError::Tls(e.to_string()))?;

    let san_hosts = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "*.hoyoverse.com".to_string(),
        "*.yuanshen.com".to_string(),
        "*.mihoyo.com".to_string(),
        "*.genshinimpact.com".to_string(),
        "sdk-os-static.hoyoverse.com".to_string(),
        "hk4e-sdk-os.hoyoverse.com".to_string(),
        "dispatchosglobal.yuanshen.com".to_string(),
        "osuspider.yuanshen.com".to_string(),
    ];
    let mut leaf_params =
        CertificateParams::new(san_hosts).map_err(|e| ProtocolError::Tls(e.to_string()))?;
    let mut leaf_dn = DistinguishedName::new();
    leaf_dn.push(rcgen::DnType::CommonName, "hoyoverse.com");
    leaf_params.distinguished_name = leaf_dn;

    let leaf_key = KeyPair::generate().map_err(|e| ProtocolError::Tls(e.to_string()))?;
    let leaf_cert = leaf_params
        .signed_by(&leaf_key, &ca_cert, &ca_key)
        .map_err(|e| ProtocolError::Tls(e.to_string()))?;

    let cert_chain = vec![
        CertificateDer::from(leaf_cert.der().to_vec()),
        CertificateDer::from(ca_cert.der().to_vec()),
    ];
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));

    let server_cfg = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(cert_chain, key_der)
        .map_err(|e| ProtocolError::Tls(e.to_string()))?;

    Ok(LocalTlsContext {
        acceptor: TlsAcceptor::from(Arc::new(server_cfg)),
        ca_cert_pem: ca_cert.pem(),
    })
}
