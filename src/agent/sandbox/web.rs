//! Public-network validation is shared by the browser and the proxy.
use std::net::IpAddr;
#[cfg(unix)]
mod gateway;
#[cfg(unix)]
pub(in crate::agent) use gateway::Gateway;
#[cfg(windows)]
pub(in crate::agent) enum Gateway {}

fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !matches!(a, 0 | 224..=255)
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 198 && (b == 18 || b == 19))
                && !matches!((a, b, c), (192, 0, 0) | (192, 88, 99) | (168, 63, 129))
        }
        IpAddr::V6(ip) => {
            // Native unicast only. No IPv4 mappings, tunnels or metadata ranges.
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && a != 0x2002
                && a != 0x3fff
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
        }
    }
}

fn host_allowed(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = name.parse() {
        return public(ip);
    }
    name.contains('.')
        && name.len() <= 253
        && ![
            ".localhost",
            ".local",
            ".internal",
            ".lan",
            ".home",
            ".invalid",
            ".test",
            ".onion",
            ".arpa",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
        && name.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

pub(in crate::agent) fn web_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|name| host_allowed(name.trim_matches(['[', ']'])))
        && raw.len() <= 4096
        && !raw.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routability_and_url_validation() {
        for target in [
            "0.0.0.0",
            "10.2.3.4",
            "100.64.0.1",
            "127.0.0.2",
            "198.18.9.1",
            "224.0.0.11",
            "192.168.0.1",
            "169.254.169.254",
            "::1",
            "::ffff:127.0.0.1",
            "2002:7f00:1::1",
            "fe80::1",
            "fd00::2",
            "2001:db8::1",
        ] {
            assert!(!public(target.parse().unwrap()), "{target}");
        }
        for url in [
            "file:///etc/hosts",
            "https://127.1",
            "https://user@example.com/",
            "https://[::1]",
            "https://metadata.google.internal/",
            "https://localhost/",
            "https://example.com:8443",
            "https://0x7f000001/",
        ] {
            assert!(!web_url(url), "{url}");
        }
        assert!(web_url("https://example.com/index.html"));
        assert!(web_url("http://example.org"));
        assert!(public("2606:4700:4700::1111".parse().unwrap()));
    }
}
