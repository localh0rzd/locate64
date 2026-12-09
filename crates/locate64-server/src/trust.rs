//! Trusted proxies: which TCP peers may vouch for a User through the
//! trusted auth header and for a client address through `X-Forwarded-For`.
//!
//! Trust is decided by the TCP peer address alone, never by a header.
use axum::http::{HeaderMap, HeaderName};
use std::net::{IpAddr, SocketAddr};

/// Header names that are never usable as the trusted auth header: they
/// already mean something else to the Server.
const RESERVED_HEADERS: [&str; 4] = [
    "authorization",
    "cookie",
    "x-forwarded-for",
    crate::auth::CSRF_HEADER,
];

/// An address range (`172.16.0.0/12`, `fd00::/8`) or a single address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedProxy {
    net: IpAddr,
    prefix: u8,
}

impl TrustedProxy {
    /// `addr` or `addr/prefix`, IPv4 or IPv6. Strict: the prefix must fit
    /// the address family and no host bits may be set (`10.0.0.1/8` is
    /// most likely a typo, so it is refused rather than widened).
    /// IPv4-mapped IPv6 ranges are refused: peers with such an address are
    /// treated as IPv4, so write the range as IPv4.
    pub fn parse(text: &str) -> Result<TrustedProxy, String> {
        let text = text.trim();
        let bad = |why: &str| format!("`{text}` is not a trusted proxy address or range: {why}");
        let (addr, prefix) = match text.split_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix)),
            None => (text, None),
        };
        let net: IpAddr = addr
            .parse()
            .map_err(|_| bad("expected an IP address like 172.16.0.0/12"))?;
        if let IpAddr::V6(v6) = net
            && v6.to_ipv4_mapped().is_some()
        {
            return Err(bad("write an IPv4-mapped range as IPv4"));
        }
        let max = if net.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            None => max,
            Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => p
                .parse::<u8>()
                .ok()
                .filter(|p| *p <= max)
                .ok_or_else(|| bad(&format!("the prefix must be at most {max}")))?,
            Some(_) => return Err(bad("the prefix must be a whole number")),
        };
        let proxy = TrustedProxy { net, prefix };
        if proxy.masked(net) != Some(proxy.net_bits()) {
            return Err(bad("host bits are set after the prefix"));
        }
        Ok(proxy)
    }

    fn net_bits(&self) -> u128 {
        bits(self.net)
    }

    /// The bits of `ip` under this range's prefix; `None` for the other
    /// address family.
    fn masked(&self, ip: IpAddr) -> Option<u128> {
        if ip.is_ipv4() != self.net.is_ipv4() {
            return None;
        }
        let width = if ip.is_ipv4() { 32 } else { 128 };
        let drop = u32::from(width - self.prefix);
        let value = bits(ip);
        Some(if drop >= 128 {
            0
        } else {
            (value >> drop) << drop
        })
    }

    fn contains(&self, ip: IpAddr) -> bool {
        self.masked(ip) == Some(self.net_bits())
    }
}

fn bits(ip: IpAddr) -> u128 {
    match ip {
        IpAddr::V4(a) => u128::from(u32::from(a)),
        IpAddr::V6(a) => u128::from(a),
    }
}

/// The peers trusted to vouch for a User through the trusted auth header
/// and for a client address through `X-Forwarded-For`. Empty trusts nobody.
#[derive(Clone, Debug, Default)]
pub struct TrustedProxies(Vec<TrustedProxy>);

impl TrustedProxies {
    pub fn new(list: Vec<TrustedProxy>) -> TrustedProxies {
        TrustedProxies(list)
    }

    /// A comma-separated list. An empty or all-blank text is the empty
    /// list (so the Docker default can be switched off); an empty entry
    /// inside a non-empty list is an error.
    pub fn parse(text: &str) -> Result<TrustedProxies, String> {
        if text.trim().is_empty() {
            return Ok(TrustedProxies::default());
        }
        text.split(',')
            .map(TrustedProxy::parse)
            .collect::<Result<_, _>>()
            .map(TrustedProxies)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `peer` (the TCP peer; an IPv4-mapped IPv6 address counts as
    /// the IPv4 one) is a trusted proxy.
    pub fn is_trusted(&self, peer: IpAddr) -> bool {
        let peer = peer.to_canonical();
        self.0.iter().any(|p| p.contains(peer))
    }

    /// The address of the client behind `peer`. From an untrusted peer that
    /// is the peer. From a trusted proxy it is the first address from the
    /// right of `X-Forwarded-For` that is not itself a trusted proxy, since
    /// each proxy appends the address it saw and the left side is
    /// client-supplied. An entry that is not an address (or not text) ends
    /// the walk at the hop before it.
    pub fn client_ip(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let peer = peer.to_canonical();
        if !self.is_trusted(peer) {
            return peer;
        }
        let entries: Vec<&[u8]> = headers
            .get_all("x-forwarded-for")
            .iter()
            .flat_map(|v| v.as_bytes().split(|b| *b == b','))
            .collect();
        let mut hop = peer;
        for entry in entries.into_iter().rev() {
            let Some(ip) = std::str::from_utf8(entry)
                .ok()
                .and_then(|e| forwarded_address(e.trim()))
            else {
                return hop;
            };
            if !self.is_trusted(ip) {
                return ip;
            }
            hop = ip;
        }
        hop
    }
}

/// Forward-auth settings: the header that names the User, and whether
/// unknown Users are created. Off by default. Which peers may send the
/// header is [`TrustedProxies`].
#[derive(Clone, Debug, Default)]
pub struct HeaderAuth {
    header: Option<HeaderName>,
    auto_create: bool,
}

impl HeaderAuth {
    /// `header` (e.g. `Remote-User`) carries the User's name; `None`
    /// switches header authentication off. With `auto_create`, an unknown
    /// header User is created (passwordless, not Admin) on their first
    /// request; otherwise they are refused.
    pub fn new(header: Option<&str>, auto_create: bool) -> Result<HeaderAuth, String> {
        let header = header
            .map(|name| {
                let parsed = HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| format!("`{name}` is not a valid header name"))?;
                if RESERVED_HEADERS.contains(&parsed.as_str()) {
                    return Err(format!("`{name}` cannot carry the User's name"));
                }
                Ok(parsed)
            })
            .transpose()?;
        Ok(HeaderAuth {
            header,
            auto_create,
        })
    }

    pub fn header_name(&self) -> Option<&str> {
        self.header.as_ref().map(HeaderName::as_str)
    }

    pub fn auto_create(&self) -> bool {
        self.auto_create
    }
}

/// An `X-Forwarded-For` entry: an address, possibly with a port or in
/// brackets.
fn forwarded_address(entry: &str) -> Option<IpAddr> {
    entry
        .parse::<IpAddr>()
        .or_else(|_| entry.parse::<SocketAddr>().map(|s| s.ip()))
        .or_else(|_| entry.trim_matches(['[', ']']).parse::<IpAddr>())
        .ok()
        .map(|ip| ip.to_canonical())
}

impl std::fmt::Display for TrustedProxy {
    /// `addr`, or `addr/prefix` for a range.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let full = if self.net.is_ipv4() { 32 } else { 128 };
        if self.prefix == full {
            write!(f, "{}", self.net)
        } else {
            write!(f, "{}/{}", self.net, self.prefix)
        }
    }
}

impl TrustedProxies {
    /// The entries, comma-separated, for the startup summary.
    pub fn describe(&self) -> String {
        let list: Vec<String> = self.0.iter().map(ToString::to_string).collect();
        list.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trust(list: &[&str]) -> TrustedProxies {
        TrustedProxies::new(
            list.iter()
                .map(|p| TrustedProxy::parse(p).unwrap())
                .collect(),
        )
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn ranges_match_by_prefix_in_both_families() {
        let t = trust(&["172.16.0.0/12", "fd00::/8", "192.0.2.9", "::1"]);
        for yes in [
            "172.16.0.1",
            "172.31.255.255",
            "fd12::1",
            "192.0.2.9",
            "::1",
        ] {
            assert!(t.is_trusted(ip(yes)), "{yes}");
        }
        for no in [
            "172.32.0.1",
            "172.15.255.255",
            "fe00::1",
            "192.0.2.10",
            "::2",
        ] {
            assert!(!t.is_trusted(ip(no)), "{no}");
        }
        assert!(trust(&["0.0.0.0/0"]).is_trusted(ip("8.8.8.8")));
        assert!(!trust(&["0.0.0.0/0"]).is_trusted(ip("::1")));
    }

    #[test]
    fn an_ipv4_mapped_peer_is_treated_as_ipv4() {
        let t = trust(&["172.16.0.0/12"]);
        assert!(t.is_trusted(ip("::ffff:172.17.0.2")));
        assert!(!t.is_trusted(ip("::ffff:8.8.8.8")));
    }

    fn headers(values: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in values {
            h.append("x-forwarded-for", v.parse().unwrap());
        }
        h
    }

    #[test]
    fn the_client_is_the_first_untrusted_address_from_the_right() {
        let t = trust(&["10.0.0.0/8"]);
        let h = headers(&["1.1.1.1, 2.2.2.2", "10.1.1.1, 10.2.2.2"]);
        assert_eq!(t.client_ip(ip("10.0.0.1"), &h), ip("2.2.2.2"));
        // all hops trusted: the left-most one
        assert_eq!(
            t.client_ip(ip("10.0.0.1"), &headers(&["10.5.5.5"])),
            ip("10.5.5.5")
        );
        assert_eq!(t.client_ip(ip("10.0.0.1"), &headers(&[])), ip("10.0.0.1"));
        // ports, brackets and mapped addresses
        assert_eq!(
            t.client_ip(ip("10.0.0.1"), &headers(&["[2001:db8::1]:443"])),
            ip("2001:db8::1")
        );
        assert_eq!(
            t.client_ip(ip("10.0.0.1"), &headers(&["::ffff:9.9.9.9"])),
            ip("9.9.9.9")
        );
    }

    #[test]
    fn garbage_ends_the_walk_at_the_hop_before_it() {
        let t = trust(&["10.0.0.0/8"]);
        let h = headers(&["1.1.1.1, nonsense, 10.9.9.9"]);
        assert_eq!(t.client_ip(ip("10.0.0.1"), &h), ip("10.9.9.9"));
        assert_eq!(
            t.client_ip(ip("10.0.0.1"), &headers(&["nonsense"])),
            ip("10.0.0.1")
        );
    }

    #[test]
    fn an_untrusted_peer_is_its_own_client() {
        let t = trust(&["10.0.0.0/8"]);
        assert_eq!(
            t.client_ip(ip("::ffff:8.8.8.8"), &headers(&["1.1.1.1"])),
            ip("8.8.8.8")
        );
    }

    #[test]
    fn a_non_text_line_only_spoils_its_own_entries() {
        let t = trust(&["10.0.0.0/8"]);
        let mut h = HeaderMap::new();
        h.append(
            "x-forwarded-for",
            axum::http::HeaderValue::from_bytes(b"\xff\xfe, 1.1.1.1").unwrap(),
        );
        assert_eq!(t.client_ip(ip("10.0.0.1"), &h), ip("1.1.1.1"));
        // a bad entry right of the client ends the walk before it
        let mut h = HeaderMap::new();
        h.append(
            "x-forwarded-for",
            axum::http::HeaderValue::from_bytes(b"1.1.1.1, \xff").unwrap(),
        );
        assert_eq!(t.client_ip(ip("10.0.0.1"), &h), ip("10.0.0.1"));
    }
}
