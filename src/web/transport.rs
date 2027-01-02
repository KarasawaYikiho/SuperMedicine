//! TLS for an explicitly selected TCP listener. Socket binding, authentication
//! and the decision to expose routes belong to the caller.
use crate::app::{Error, Result};
use axum::serve::Listener;
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use std::{
    io::{self, Read},
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self, ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
        server::ParsedCertificate,
        sign::{CertifiedKey, SingleCertAndKey},
    },
    server::TlsStream,
};

#[cfg(test)]
mod tests;

const MAX_PEM_BYTES: u64 = 1024 * 1024;
const MAX_HANDSHAKES: usize = 32;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const INVALID: Error = Error::Invalid("请提供本机 PEM 证书链及与首张证书匹配的单个未加密私钥。");

fn pem<T: PemObject>(path: &Path, limit: usize) -> Result<Vec<T>> {
    let (file, len) = super::access::open_local(path, MAX_PEM_BYTES).ok_or(INVALID)?;
    // Consume the iterator through EOF to reject malformed trailing sections
    // and multiple candidate keys. Never include input paths or parser errors
    // in diagnostics.
    let mut reader = file.take(len + 1);
    let objects = T::pem_reader_iter(&mut reader)
        .take(limit + 1)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| INVALID)?;
    if objects.is_empty() || objects.len() > limit || reader.limit() != 1 {
        return Err(INVALID);
    }
    Ok(objects)
}

pub(super) struct Tls(TlsAcceptor);

impl Tls {
    /// Validate credentials before binding. Trust, expiry and the requested
    /// hostname are checked by the connecting client against its own roots.
    pub(super) fn load(chain: &Path, key: &Path) -> Result<Self> {
        let certs = pem::<CertificateDer<'static>>(chain, 32)?;
        for cert in &certs {
            ParsedCertificate::try_from(cert).map_err(|_| INVALID)?;
        }
        let private = pem::<PrivateKeyDer<'static>>(key, 1)?
            .pop()
            .ok_or(INVALID)?;
        let provider = rustls::crypto::aws_lc_rs::default_provider();
        let certified = CertifiedKey::from_der(certs, private, &provider).map_err(|_| INVALID)?;
        // Fail closed even if a signing implementation cannot expose its
        // public key and from_der accepts an unknown match.
        certified.keys_match().map_err(|_| INVALID)?;
        let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
            .map_err(|_| INVALID)?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(SingleCertAndKey::from(certified)));
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self(TlsAcceptor::from(Arc::new(config))))
    }

    pub(super) fn listener(self, tcp: TcpListener) -> TlsListener {
        TlsListener {
            tcp,
            acceptor: self.0,
            pending: FuturesUnordered::new(),
            deadline: HANDSHAKE_TIMEOUT,
        }
    }
}

type Connection = (TlsStream<TcpStream>, SocketAddr);

/// All pending handshakes are owned here, never detached tasks. Axum drops
/// this listener on graceful shutdown, closing stalled sockets immediately.
pub(super) struct TlsListener {
    tcp: TcpListener,
    acceptor: TlsAcceptor,
    pending: FuturesUnordered<BoxFuture<'static, Option<Connection>>>,
    deadline: Duration,
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.tcp.local_addr()
    }

    async fn accept(&mut self) -> Connection {
        loop {
            tokio::select! {
                biased;
                Some(done) = self.pending.next(), if !self.pending.is_empty() => {
                    if let Some(connection) = done {
                        return connection;
                    }
                }
                (socket, peer) = Listener::accept(&mut self.tcp), if self.pending.len() < MAX_HANDSHAKES => {
                    let handshake = timeout(self.deadline, self.acceptor.accept(socket));
                    self.pending.push(Box::pin(async move {
                        // Discard plaintext, malformed and expired handshakes.
                        // Never log peer-controlled records or downgrade to HTTP.
                        Some((handshake.await.ok()?.ok()?, peer))
                    }));
                }
            }
        }
    }
}
