//! A server on the internet names the addresses for its login, and the gateway asks them. This keeps such a server from
//! sending the gateway to machines in the owner's own network.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tokio::net::lookup_host;
use url::{Host, Url};

/// Resolves names, but only to addresses on the internet.
pub struct OnlyOutside;

impl Resolve for OnlyOutside {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = lookup_host((name.as_str(), 0)).await?.collect();
            let outside: Vec<_> = found.into_iter().filter(|address| !is_inside(address.ip())).collect();
            if outside.is_empty() {
                return Err(format!("{} is not on the internet", name.as_str()).into());
            }
            Ok(Box::new(outside.into_iter()) as Addrs)
        })
    }
}

/// Whether an address is written as numbers that lead inside. The resolver never sees those.
pub fn is_inside_literal(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(address)) => is_inside(address.into()),
        Some(Host::Ipv6(address)) => is_inside(address.into()),
        _ => false,
    }
}

/// Whether the owner runs this server in their own network. Then its login may be there as well. A name with addresses on
/// both sides does not count: anyone can add an address of the owner's network to their own name.
pub async fn is_own(server: &Url) -> bool {
    let Some(host) = server.host_str() else { return false };
    if is_inside_literal(server) {
        return true;
    }
    let Ok(found) = lookup_host((host, 0)).await else { return false };
    let mut found = found.peekable();
    found.peek().is_some() && found.all(|address| is_inside(address.ip()))
}

fn is_inside(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_inside_v4(address),
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(address) => is_inside_v4(address),
            None => is_inside_v6(address),
        },
    }
}

fn is_inside_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_broadcast()
        || address.is_documentation()
        || a == 0
        || a >= 240
        // Shared by the customers of a provider, and used by overlay networks such as Tailscale.
        || a == 100 && (64..128).contains(&b)
        || a == 198 && (18..20).contains(&b)
        || (a, b, c) == (192, 0, 0)
}

fn is_inside_v6(address: Ipv6Addr) -> bool {
    let segments = address.segments();
    address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        || address.is_unique_local()
        || address.is_unicast_link_local()
        // Addresses of IPv4 in another form.
        || segments[..2] == [0x64, 0xff9b]
        || segments[0] == 0x2002
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_inside_are_recognized_in_every_form() {
        for inside in [
            "127.0.0.1",
            "10.0.0.8",
            "172.17.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.100.1.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
        ] {
            assert!(is_inside(inside.parse().unwrap()), "{inside}");
        }
        for outside in ["1.1.1.1", "172.32.0.1", "100.128.0.1", "2606:4700::1111"] {
            assert!(!is_inside(outside.parse().unwrap()), "{outside}");
        }
    }

    #[tokio::test]
    async fn names_that_lead_inside_are_not_resolved() {
        assert!(OnlyOutside.resolve("localhost".parse().unwrap()).await.is_err());
        assert!(is_own(&"http://localhost:1/".parse().unwrap()).await);
    }
}
