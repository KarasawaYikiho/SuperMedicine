//! An authenticated server is bound to one explicit address. Only the
//! loopback workbench can run without TLS or opt into HTTP shutdown.
use super::{App, Control, Error, Result, access::AccessToken, application, transport::Tls};
use std::{future::Future, net::SocketAddr, path::Path, sync::Arc};
use tokio::{net::TcpListener, sync::Notify};

const ADDRESS: Error = Error::Invalid("请指定本机的单个 IP 地址。");
const PROTECTED: Error = Error::Invalid(
    "跨设备访问需要 --auth-token-file、--tls-cert 和 --tls-key，且不可设置 --allow-shutdown。",
);

#[derive(Clone)]
pub(super) struct Boundary {
    authority: String,
    explicit: String,
    origin: String,
    pub token: Option<AccessToken>,
}

fn valid_address(addr: SocketAddr) -> bool {
    let ip = addr.ip();
    ip == ip.to_canonical()
        && !matches!(addr, SocketAddr::V6(v6) if v6.scope_id() != 0)
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, std::net::IpAddr::V4(v4) if v4.is_broadcast())
}

impl Boundary {
    pub fn new(addr: SocketAddr, token: Option<AccessToken>) -> Result<Self> {
        if !valid_address(addr) || addr.port() == 0 {
            return Err(ADDRESS);
        }
        if token.is_none() && !addr.ip().is_loopback() {
            return Err(PROTECTED);
        }
        let (scheme, default_port) = if token.is_some() {
            ("https", 443)
        } else {
            ("http", 80)
        };
        let authority = if addr.port() != default_port {
            addr.to_string()
        } else if addr.is_ipv6() {
            format!("[{}]", addr.ip())
        } else {
            addr.ip().to_string()
        };
        let origin = format!("{scheme}://{authority}");
        Ok(Self {
            authority,
            explicit: addr.to_string(),
            origin,
            token,
        })
    }

    // Browsers omit default ports. A client spelling out :80 or :443 is
    // still on the same origin. Never accept another address or port.
    pub(super) fn allows_host(&self, host: &str) -> bool {
        host == self.authority || host == self.explicit
    }

    pub(super) fn allows_origin(&self, origin: &str) -> bool {
        let prefix = if self.token.is_some() {
            "https://"
        } else {
            "http://"
        };
        origin
            .strip_prefix(prefix)
            .is_some_and(|host| self.allows_host(host))
    }
}

pub struct Server {
    tcp: TcpListener,
    tls: Option<Tls>,
    boundary: Boundary,
    allow_shutdown: bool,
}

impl Server {
    pub(super) fn local(tcp: TcpListener, allow_shutdown: bool) -> Result<Self> {
        let boundary = Boundary::new(tcp.local_addr().map_err(|_| Error::Internal)?, None)?;
        Ok(Self {
            tcp,
            tls: None,
            boundary,
            allow_shutdown,
        })
    }

    pub async fn bind(
        addr: SocketAddr,
        token: Option<&Path>,
        cert: Option<&Path>,
        key: Option<&Path>,
        allow_shutdown: bool,
    ) -> Result<Self> {
        if !valid_address(addr) {
            return Err(ADDRESS);
        }
        // Fully validate files before creating a listening socket.
        let (token, tls) = match (token, cert, key) {
            (None, None, None) if addr.ip().is_loopback() => (None, None),
            (Some(token), Some(cert), Some(key)) if !allow_shutdown => {
                (Some(AccessToken::load(token)?), Some(Tls::load(cert, key)?))
            }
            _ => return Err(PROTECTED),
        };
        let tcp = TcpListener::bind(addr)
            .await
            .map_err(|_| Error::Invalid("无法监听指定地址，请检查本机 IP 和端口。"))?;
        if token.is_none() {
            return Self::local(tcp, allow_shutdown);
        }
        let boundary = Boundary::new(tcp.local_addr().map_err(|_| Error::Internal)?, token)?;
        Ok(Self {
            tcp,
            tls,
            boundary,
            allow_shutdown,
        })
    }

    pub fn origin(&self) -> &str {
        &self.boundary.origin
    }

    pub async fn serve(
        self,
        app: App,
        stop: impl Future<Output = ()> + Send + 'static,
    ) -> Result<()> {
        let signal = Arc::new(Notify::new());
        let control = Control(self.allow_shutdown.then(|| signal.clone()));
        let router = application(app, self.boundary, control, false);
        let shutdown = async move {
            tokio::select! {
                _ = stop => {}
                _ = signal.notified() => {}
            }
        };
        if let Some(tls) = self.tls {
            axum::serve(tls.listener(self.tcp), router)
                .with_graceful_shutdown(shutdown)
                .await
        } else {
            axum::serve(self.tcp, router)
                .with_graceful_shutdown(shutdown)
                .await
        }
        .map_err(|_| Error::Internal)
    }
}
