//! Where the other players may find this computer.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};

/// Anywhere on the internet. Nothing is ever sent there.
const FAR: [IpAddr; 2] = [
    IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
    IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, 0x1111)),
];

/// The addresses from which this computer talks to `relay` and to the internet, which are mostly the
/// same. Those of other networks it is in are nobody's business, and a browser does not tell them
/// either. Only a computer without a network has nothing but the one of itself.
pub fn own(relay: IpAddr) -> Vec<IpAddr> {
    let mut all = Vec::new();
    for to in [relay].into_iter().chain(FAR) {
        let address = towards(to).filter(|ip| !ip.is_loopback() && !all.contains(ip));
        all.extend(address);
    }
    if all.is_empty() {
        all.push(Ipv4Addr::LOCALHOST.into());
    }
    all
}

/// The system knows it without a packet on the way.
fn towards(to: IpAddr) -> Option<IpAddr> {
    let any: IpAddr = match to {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = UdpSocket::bind((any, 0)).ok()?;
    socket.connect((to, 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_addresses_in_use() {
        let all = own(Ipv4Addr::LOCALHOST.into());
        assert!((1..=2).contains(&all.len()), "{all:?}");
        assert!(all.iter().all(|ip| !ip.is_unspecified()));
        for ip in &all {
            UdpSocket::bind((*ip, 0)).unwrap();
        }
        // What it uses towards itself is the same as what it uses towards the internet.
        assert_eq!(own(all[0]), all);
    }

    #[test]
    fn the_way_to_the_own_computer_is_the_shortest() {
        assert_eq!(
            towards(Ipv4Addr::LOCALHOST.into()),
            Some(Ipv4Addr::LOCALHOST.into())
        );
    }
}
