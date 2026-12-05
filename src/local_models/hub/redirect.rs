//! HTTPS origins and address checks on public Hub downloads.
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::net::{IpAddr, SocketAddr};
use url::Url;

fn storage_host(host: &str) -> bool {
    matches!(
        host,
        "huggingface.co"
            | "cdn-lfs.huggingface.co"
            | "cdn-lfs.hf.co"
            | "cdn-lfs-us-1.hf.co"
            | "cdn-lfs-eu-1.hf.co"
            | "us.aws.cdn.hf.co"
            | "us.gcp.cdn.hf.co"
            | "eu.aws.cdn.hf.co"
            | "eu.gcp.cdn.hf.co"
            | "cas-bridge-direct.xethub.hf.co"
            | "cas-bridge.xethub.hf.co"
            | "cas-bridge.xethub-eu.hf.co"
            | "cas-server.xethub.hf.co"
            | "cas-server.xethub-eu.hf.co"
            | "transfer.xethub.hf.co"
            | "transfer.xethub-eu.hf.co"
    )
}

pub(super) fn permitted(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && url.host_str().is_some_and(storage_host)
}

fn public_address(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(matches!(a, 0 | 10 | 127 | 224..=255)
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192
                    && (b == 168 || (b == 0 && matches!(c, 0 | 2)) || (b == 88 && c == 99)))
                || (a == 198 && ((18..=19).contains(&b) || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113))
        }
        IpAddr::V6(ip) => {
            // DNS64 embeds the destination IPv4 address in the well-known /96.
            if let [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] = ip.segments() {
                let [a, b] = hi.to_be_bytes();
                let [c, d] = lo.to_be_bytes();
                return public_address([a, b, c, d].into());
            }
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

pub(super) struct Resolver;

impl Resolve for Resolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            // A proxy configured on the user's machine has its own address policy.
            let public = storage_host(name.as_str());
            let addresses: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if public
                && addresses
                    .iter()
                    .any(|address| !public_address(address.ip()))
            {
                return Err("Hub storage resolves outside the public network".into());
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_require_a_trusted_download_origin() -> Result<(), url::ParseError> {
        for host in [
            "huggingface.co",
            "cas-bridge.xethub.hf.co",
            "us.aws.cdn.hf.co",
        ] {
            assert!(permitted(&Url::parse(&format!("https://{host}/weights"))?));
        }
        for url in [
            "http://huggingface.co/",
            "https://huggingface.co:8443/",
            "https://user@huggingface.co/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://example.org/",
        ] {
            assert!(!permitted(&Url::parse(url)?));
        }
        Ok(())
    }

    #[test]
    fn storage_connections_require_public_addresses() -> Result<(), std::net::AddrParseError> {
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "169.254.169.254",
            "::ffff:10.0.0.1",
            "64:ff9b::7f00:1",
            "fc00::1",
            "fe80::1",
        ] {
            assert!(!public_address(ip.parse()?));
        }
        assert!(public_address("64:ff9b::101:101".parse()?));
        assert!(public_address("1.1.1.1".parse()?));
        Ok(())
    }
}
