//! Who is calling: the visitor's IP address, from `CF-Connecting-IP`.
//!
//! The header can be trusted because the API listens on loopback only and the only thing
//! that reaches it is cloudflared (AGENTS.md rule 6), which sets it on every request from
//! the internet. Without it (local development) the socket's peer address is used. A
//! header that is present but isn't an IP address is refused rather than ignored.
//!
//! The raw address is never logged or stored (AGENTS.md rule 8): limits and sessions use
//! a `ClientKey`, and the audit log stores only a keyed hash of it.

use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap};

use crate::error::ApiError;

pub const CF_CONNECTING_IP: &str = "cf-connecting-ip";

/// The visitor's address, or `None` if it can't be told.
pub fn client_ip(headers: &HeaderMap, extensions: &Extensions) -> Option<IpAddr> {
    if let Some(value) = headers.get(CF_CONNECTING_IP) {
        return value.to_str().ok()?.trim().parse().ok();
    }
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip())
}

/// Extractor for the visitor's address. Rejects the request (400) if it can't be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, ApiError> {
        client_ip(&parts.headers, &parts.extensions)
            .map(Self)
            .ok_or(ApiError::BadRequest("cannot tell the client address"))
    }
}

/// What limits and sessions are keyed by: an IPv4 address, or the /64 network of an IPv6
/// address. A home or phone connection usually gets a whole /64 and can use any address
/// in it, so keying by the full IPv6 address would make rate limits easy to dodge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientKey {
    V4([u8; 4]),
    V6([u8; 8]),
}

impl From<IpAddr> for ClientKey {
    fn from(ip: IpAddr) -> Self {
        match ip.to_canonical() {
            IpAddr::V4(v4) => Self::V4(v4.octets()),
            IpAddr::V6(v6) => {
                let mut net = [0u8; 8];
                net.copy_from_slice(&v6.octets()[..8]);
                Self::V6(net)
            }
        }
    }
}

impl ClientKey {
    /// Bytes for keyed hashes, tagged so a v4 key can't collide with a v6 one.
    pub fn to_bytes(self) -> Vec<u8> {
        match self {
            Self::V4(octets) => [&[4u8][..], &octets].concat(),
            Self::V6(net) => [&[6u8][..], &net].concat(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn header_wins_then_peer_address() {
        let mut headers = HeaderMap::new();
        let mut ext = Extensions::new();
        assert_eq!(client_ip(&headers, &ext), None);

        ext.insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 5000))));
        assert_eq!(client_ip(&headers, &ext), Some(ip("127.0.0.1")));

        headers.insert(CF_CONNECTING_IP, HeaderValue::from_static("203.0.113.7"));
        assert_eq!(client_ip(&headers, &ext), Some(ip("203.0.113.7")));
        headers.insert(CF_CONNECTING_IP, HeaderValue::from_static("2001:db8::1"));
        assert_eq!(client_ip(&headers, &ext), Some(ip("2001:db8::1")));

        // A bad header is refused, not replaced by the peer address.
        headers.insert(
            CF_CONNECTING_IP,
            HeaderValue::from_static("1.2.3.4, 5.6.7.8"),
        );
        assert_eq!(client_ip(&headers, &ext), None);
    }

    #[test]
    fn ipv6_is_keyed_by_its_64_network() {
        let a = ClientKey::from(ip("2001:db8:1:2:aaaa::1"));
        let b = ClientKey::from(ip("2001:db8:1:2:bbbb::9"));
        let c = ClientKey::from(ip("2001:db8:1:3::1"));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(
            ClientKey::from(ip("::ffff:203.0.113.7")),
            ClientKey::from(ip("203.0.113.7")),
            "IPv4-mapped addresses count as IPv4"
        );
        assert_ne!(
            ClientKey::from(ip("203.0.113.7")).to_bytes(),
            ClientKey::from(ip("203.0.113.8")).to_bytes()
        );
    }
}
