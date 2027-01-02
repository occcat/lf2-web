//! Browsers hide their addresses in the local network behind names that they make up. The system
//! finds the computer all the same: it asks the whole network (mDNS).
//!
//! Without that the browser can still call from there. But the firewall of Windows drops whatever
//! comes from where nothing was sent to.

use std::net::{IpAddr, ToSocketAddrs};

/// The name in place of an address, if it is one of a browser: a UUID in front of `.local`. Nobody
/// gets this computer to look for anything else.
pub fn hidden(candidate: &str) -> Option<&str> {
    let mut words = candidate.split_whitespace();
    let is_udp = words.nth(2)?.eq_ignore_ascii_case("udp");
    let name = words.nth(1)?;
    let id = name.strip_suffix(".local")?;
    let fits = |(i, byte): (usize, u8)| match i {
        8 | 13 | 18 | 23 => byte == b'-',
        _ => byte.is_ascii_hexdigit(),
    };
    (is_udp && id.len() == 36 && id.bytes().enumerate().all(fits)).then_some(name)
}

/// This can take seconds, and much longer than that if there is no such computer.
pub fn look_up(name: &str) -> Vec<IpAddr> {
    let found = (name, 0).to_socket_addrs();
    let mut all: Vec<IpAddr> = Vec::new();
    for ip in found.into_iter().flatten().map(|address| address.ip()) {
        if !all.contains(&ip) {
            all.push(ip);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_of_browsers_are_looked_up() {
        let name = "0f3b2c1d-8a7e-4c55-9b1f-00aa11bb22cc.local";
        let said = |name: &str| format!("candidate:1 1 udp 2113937151 {name} 50123 typ host");
        assert_eq!(hidden(&said(name)), Some(name));
        let upper = name.to_uppercase().replace("LOCAL", "local");
        assert_eq!(hidden(&said(&upper)), Some(&upper[..]));
        for other in [
            "192.168.0.2",
            "printer.local",
            "0f3b2c1d-8a7e-4c55-9b1f-00aa11bb22cc",
            "0f3b2c1d-8a7e-4c55-9b1f-00aa11bb22cc.local.example.com",
            "0f3b2c1d-8a7e-4c55-9b1f-00aa11bb22cg.local",
            "0f3b2c1d08a7e04c5509b1f000aa11bb22cc.local",
            "x0f3b2c1d-8a7e-4c55-9b1f-00aa11bb22cc.local",
            ".local",
        ] {
            assert_eq!(hidden(&said(other)), None, "{other}");
        }
        // Nobody listens there.
        assert_eq!(hidden(&said(name).replace("udp", "tcp")), None);
        assert_eq!(hidden("candidate:1 1 udp 9"), None);
        assert_eq!(hidden(""), None);
    }

    #[test]
    fn this_computer_is_found_once_per_address() {
        let found = look_up("localhost");
        assert!(found.iter().all(IpAddr::is_loopback), "{found:?}");
        assert!((1..=2).contains(&found.len()), "{found:?}");
    }
}
