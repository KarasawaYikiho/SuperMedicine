use super::*;
use axum::{Router, routing::get};
use std::{fs, net::Ipv4Addr};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, SupportedProtocolVersion, pki_types::ServerName},
};

const WAIT: Duration = Duration::from_secs(3);
const REQUEST: &[u8] = b"GET /probe HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";

fn invalid(chain: &Path, key: &Path) {
    let err = Tls::load(chain, key)
        .err()
        .expect("invalid credentials accepted");
    assert!(matches!(err, Error::Invalid(_)));
    assert_eq!(err.to_string(), INVALID.to_string());
}

#[test]
fn rejects_missing_malformed_and_oversized_files_without_echoing_input() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("sensitive-name.pem");
    invalid(dir.path(), &file);
    invalid(&file, &file);
    for data in [
        b"".as_slice(),
        b"sensitive-data",
        b"-----BEGIN CERTIFICATE-----\nMAA=\n-----END CERTIFICATE-----\n",
        b"-----BEGIN CERTIFICATE-----\n!invalid!\n",
    ] {
        fs::write(&file, data).unwrap();
        invalid(&file, &file);
    }
    fs::File::create(&file)
        .unwrap()
        .set_len(MAX_PEM_BYTES + 1)
        .unwrap();
    invalid(&file, &file);
}

async fn loopback() -> TcpListener {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap()
}

// No certificate or external tool is needed for a stalled ClientHello.
async fn stalled_listener() -> TlsListener {
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_no_client_auth()
    .with_cert_resolver(Arc::new(rustls::server::ResolvesServerCertUsingSni::new()));
    Tls(TlsAcceptor::from(Arc::new(config))).listener(loopback().await)
}

async fn closed(socket: &mut TcpStream) {
    timeout(WAIT, async {
        let mut byte = [0];
        let mut alert = false;
        loop {
            match socket.read(&mut byte).await {
                Ok(0) => return,
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    return;
                }
                // rustls may send a single fatal TLS alert before closing a
                // socket whose first record was a plaintext HTTP request.
                Ok(1) if !alert && byte == [21] => {
                    let mut rest = [0; 6];
                    socket.read_exact(&mut rest).await.unwrap();
                    assert!(matches!(rest, [3, 0..=3, 0, 2, 2, _]));
                    alert = true;
                }
                _ => panic!("expected a closed connection without an HTTP response"),
            }
        }
    })
    .await
    .expect("socket stayed open");
}

#[tokio::test]
async fn incomplete_handshake_expires_and_releases_its_slot() {
    let mut listener = stalled_listener().await;
    listener.deadline = Duration::from_millis(60);
    let mut slow = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    tokio::select! {
        _ = listener.accept() => panic!("incomplete TLS accepted"),
        _ = closed(&mut slow) => (),
    }
    assert!(listener.pending.is_empty());
}

#[tokio::test]
async fn handshake_limit_and_listener_drop_close_pending_sockets() {
    let mut listener = stalled_listener().await;
    let mut sockets = Vec::new();
    for _ in 0..MAX_HANDSHAKES + 2 {
        sockets.push(
            TcpStream::connect(listener.local_addr().unwrap())
                .await
                .unwrap(),
        );
    }
    timeout(WAIT, async {
        while listener.pending.len() < MAX_HANDSHAKES {
            assert!(
                timeout(Duration::from_millis(20), listener.accept())
                    .await
                    .is_err()
            );
        }
    })
    .await
    .unwrap();
    assert_eq!(listener.pending.len(), MAX_HANDSHAKES);
    drop(listener);
    closed(&mut sockets[0]).await;
}

#[path = "../../../shared/loopback_certificate.rs"]
mod fixture;
use fixture::{issue, openssl};

#[test]
fn rejects_mismatched_duplicate_or_malformed_credentials() {
    let Some(exe) = openssl() else { return };
    let dir = tempdir().unwrap();
    let (chain, key) = issue(exe, dir.path(), "one").unwrap();
    let (_, other) = issue(exe, dir.path(), "two").unwrap();
    Tls::load(&chain, &key).unwrap();
    invalid(&chain, &other);
    fs::write(&other, fs::read(&key).unwrap().repeat(2)).unwrap();
    invalid(&chain, &other);
    fs::write(&other, "not a key").unwrap();
    invalid(&chain, &other);
    let mut data = fs::read(&chain).unwrap();
    data.extend(b"-----BEGIN CERTIFICATE-----\nMAA=\n-----END CERTIFICATE-----\n");
    fs::write(&chain, data).unwrap();
    invalid(&chain, &key);
}

async fn request(addr: SocketAddr, cert: &Path, version: &'static SupportedProtocolVersion) {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_file(cert).unwrap())
        .unwrap();
    let mut config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[version])
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let mut stream = TlsConnector::from(Arc::new(config))
        .connect(
            ServerName::try_from("127.0.0.1").unwrap(),
            TcpStream::connect(addr).await.unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stream.get_ref().1.protocol_version(), Some(version.version));
    assert_eq!(
        stream.get_ref().1.alpn_protocol(),
        Some(b"http/1.1".as_slice())
    );
    stream.write_all(REQUEST).await.unwrap();
    let mut response = Vec::new();
    while !response.ends_with(b"ready") {
        assert!(response.len() < 4096 && stream.read_buf(&mut response).await.unwrap() > 0);
    }
    assert!(response.starts_with(b"HTTP/1.1 200"));
}

#[tokio::test]
async fn https_serves_both_versions_while_stalled_and_shuts_down_cleanly() {
    let Some(exe) = openssl() else { return };
    let dir = tempdir().unwrap();
    let (cert, key) = issue(exe, dir.path(), "loopback").unwrap();
    let listener = Tls::load(&cert, &key).unwrap().listener(loopback().await);
    let addr = listener.local_addr().unwrap();
    let router = Router::new().route("/probe", get(|| async { "ready" }));
    let (stop, shutdown) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = shutdown.await;
            })
            .await
            .unwrap();
    });
    let mut slow = TcpStream::connect(addr).await.unwrap();
    slow.write_all(&[0x16]).await.unwrap();
    timeout(WAIT, async {
        let mut plain = TcpStream::connect(addr).await.unwrap();
        plain.write_all(REQUEST).await.unwrap();
        closed(&mut plain).await;
        request(addr, &cert, &rustls::version::TLS13).await;
        request(addr, &cert, &rustls::version::TLS12).await;
        stop.send(()).unwrap();
        server.await.unwrap();
        closed(&mut slow).await;
    })
    .await
    .expect("stalled handshake blocked requests or shutdown");
}
