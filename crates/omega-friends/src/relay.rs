//! The way to a Nostr relay: a WebSocket over TLS, opened with blocking calls and a timeout,
//! then read with a short one so a single thread can look after several relays and its own
//! commands in turn. NIP-01's messages are JSON arrays: `EVENT`, `REQ` and `CLOSE` go out,
//! `EVENT`, `EOSE`, `OK`, `NOTICE` and `CLOSED` come back.
//!
//! [`Connect`] opens a [`Link`]; the tests and the desktop's simulated friends open links to a
//! relay in memory ([`crate::memory::MemoryRelay`]) instead.

use std::io::{self, ErrorKind};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use serde_json::Value;
use tungstenite::{Message, WebSocket};

/// How long a relay is given to answer the connection, the TLS and the WebSocket handshakes.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a read waits for a relay once connected: short, as one thread takes turns.
const POLL_TIMEOUT: Duration = Duration::from_millis(25);

/// An open way to one relay.
pub trait Link: Send {
    fn send(&mut self, message: &Value) -> io::Result<()>;

    /// The next message from the relay, or None when none came within a moment.
    fn poll(&mut self) -> io::Result<Option<Value>>;
}

/// Opens links to relays by their address.
pub trait Connect: Send {
    fn connect(&self, url: &str) -> io::Result<Box<dyn Link>>;
}

/// Opens real links: `wss://` over TLS with Mozilla's roots, or `ws://` for a relay on this
/// network.
pub struct Tls {
    config: Arc<ClientConfig>,
}

impl Default for Tls {
    fn default() -> Self {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        // ring rather than rustls's default, aws-lc-rs, whose CMake-built C the handheld's
        // cross build would have to carry. ring is marked deprecated for lacking post-quantum
        // key exchange; a friend's presence has no need of it.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let config = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("ring's protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Tls {
            config: Arc::new(config),
        }
    }
}

/// A relay's address taken apart: whether it is secure, its host, its port and its path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Address {
    pub fn parse(url: &str) -> Option<Address> {
        let (secure, rest) = if let Some(rest) = url.strip_prefix("wss://") {
            (true, rest)
        } else {
            (false, url.strip_prefix("ws://")?)
        };
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (authority, if secure { 443 } else { 80 }),
        };
        (!host.is_empty()).then(|| Address {
            secure,
            host: host.to_string(),
            port,
            path: path.to_string(),
        })
    }
}

impl Connect for Tls {
    fn connect(&self, url: &str) -> io::Result<Box<dyn Link>> {
        let address = Address::parse(url).ok_or_else(|| {
            io::Error::new(ErrorKind::InvalidInput, "not a ws:// or wss:// address")
        })?;
        let tcp = open_tcp(&address.host, address.port)?;
        tcp.set_read_timeout(Some(CONNECT_TIMEOUT))?;
        tcp.set_write_timeout(Some(CONNECT_TIMEOUT))?;
        tcp.set_nodelay(true)?;
        if !address.secure {
            let socket = handshake(url, tcp.try_clone()?)?;
            tcp.set_read_timeout(Some(POLL_TIMEOUT))?;
            return Ok(Box::new(Socket { socket }));
        }
        let name = ServerName::try_from(address.host)
            .map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
        let tls = ClientConnection::new(self.config.clone(), name).map_err(io::Error::other)?;
        let socket = handshake(url, StreamOwned::new(tls, tcp.try_clone()?))?;
        tcp.set_read_timeout(Some(POLL_TIMEOUT))?;
        Ok(Box::new(Socket { socket }))
    }
}

fn open_tcp(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = io::Error::new(ErrorKind::NotFound, "the relay's name did not resolve");
    for addr in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn handshake<S: io::Read + io::Write>(url: &str, stream: S) -> io::Result<WebSocket<S>> {
    match tungstenite::client::client(url, stream) {
        Ok((socket, _)) => Ok(socket),
        Err(e) => Err(io::Error::new(ErrorKind::ConnectionRefused, e.to_string())),
    }
}

struct Socket<S: io::Read + io::Write> {
    socket: WebSocket<S>,
}

impl<S: io::Read + io::Write + Send> Link for Socket<S> {
    fn send(&mut self, message: &Value) -> io::Result<()> {
        self.socket
            .send(Message::text(message.to_string()))
            .map_err(socket_error)
    }

    fn poll(&mut self) -> io::Result<Option<Value>> {
        loop {
            match self.socket.read() {
                Ok(Message::Text(text)) => {
                    // a message that is not JSON is passed over, as NIP-01 has no other kind
                    if let Ok(value) = serde_json::from_str(text.as_str()) {
                        return Ok(Some(value));
                    }
                }
                // tungstenite answers pings itself, on the next write or flush
                Ok(Message::Ping(_)) => self.socket.flush().map_err(socket_error)?,
                Ok(Message::Close(_)) => {
                    return Err(io::Error::new(
                        ErrorKind::ConnectionAborted,
                        "the relay closed",
                    ))
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    return Ok(None)
                }
                Err(e) => return Err(socket_error(e)),
            }
        }
    }
}

fn socket_error(e: tungstenite::Error) -> io::Error {
    match e {
        tungstenite::Error::Io(e) => e,
        e => io::Error::other(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relays_address_is_taken_apart() {
        assert_eq!(
            Address::parse("wss://relay.damus.io"),
            Some(Address {
                secure: true,
                host: "relay.damus.io".into(),
                port: 443,
                path: "/".into(),
            })
        );
        assert_eq!(
            Address::parse("ws://192.168.1.5:7777/nostr"),
            Some(Address {
                secure: false,
                host: "192.168.1.5".into(),
                port: 7777,
                path: "/nostr".into(),
            })
        );
        assert_eq!(Address::parse("https://relay.damus.io"), None);
        assert_eq!(Address::parse("wss://"), None);
    }
}
