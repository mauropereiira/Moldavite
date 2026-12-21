//! Where every outbound `reqwest` client starts, so each target keeps the TLS
//! stack it has shipped with. Which stack the app should use is open in #144.

/// A client builder on this target's TLS stack: the system's (native-tls)
/// where semantic search is built, and elsewhere rustls with the bundled
/// webpki roots on ring, which is what reqwest 0.12 gave those targets.
pub(crate) fn client_builder() -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    #[cfg(not(semantic_runtime))]
    let builder = builder.tls_backend_preconfigured(webpki_ring_config());
    builder
}

/// reqwest 0.12's rustls defaults: TLS 1.2 and 1.3 on ring, Mozilla's roots
/// from webpki-roots, SNI on, and HTTP/1.1 offered over ALPN.
#[cfg(not(semantic_runtime))]
fn webpki_ring_config() -> rustls::ClientConfig {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    // rustls 0.23.48 deprecated ring's provider because it has no
    // post-quantum key exchange; moving to aws-lc-rs belongs with #144.
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::ALL_VERSIONS)
        .expect("ring supports TLS 1.2 and 1.3")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config
}

#[cfg(test)]
mod tests {
    /// reqwest turns a TLS configuration it does not recognise into a build
    /// error, and the call sites fall back to `Client::default()`.
    #[test]
    fn the_builder_builds() {
        super::client_builder().build().unwrap();
    }
}
