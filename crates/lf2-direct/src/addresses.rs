//! Where the other players may find this computer.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};

/// Anywhere on the internet. Nothing is ever sent there.
const FAR: [IpAddr; 2] = [
    IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
    IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, 0x1111)),
];

/// Somewhere in the networks of homes and offices. Nothing is ever sent there either.
const NEAR: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 255, 254));

/// An address of this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Own {
    pub ip: IpAddr,
    /// It is only for others in the same network.
    is_near: bool,
}

impl Own {
    /// Whether this address may be used towards `other`.
    pub fn reaches(self, other: IpAddr) -> bool {
        !self.is_near || is_private(other)
    }
}

/// The addresses from which this computer talks to `relay` and to the internet, which are mostly the
/// same. Those of other networks it is in are nobody's business, and a browser does not tell them
/// either. Only a computer without a network has nothing but the one of itself.
///
/// A tunnel of a proxy takes all the traffic to the internet but leaves the local network alone.
/// Nobody in there can reach the end of the tunnel, so they get the address of the network as well.
/// It is not for anybody else: whoever uses a tunnel does not want to be seen without it.
pub fn own(relay: IpAddr) -> Vec<Own> {
    let mut all: Vec<Own> = Vec::new();
    let near = towards(NEAR).filter(|ip| is_private(*ip));
    let far = [relay].into_iter().chain(FAR).filter_map(towards);
    let far = far.filter(|ip| !ip.is_loopback()).map(|ip| (ip, false));
    for (ip, is_near) in far.chain(near.map(|ip| (ip, true))) {
        if all.iter().all(|own| own.ip != ip) {
            all.push(Own { ip, is_near });
        }
    }
    if all.is_empty() {
        all.push(Own {
            ip: Ipv4Addr::LOCALHOST.into(),
            is_near: false,
        });
    }
    all
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unique_local() || ip.is_unicast_link_local(),
    }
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
        assert!((1..=3).contains(&all.len()), "{all:?}");
        for own in &all {
            assert!(!own.ip.is_unspecified());
            UdpSocket::bind((own.ip, 0)).unwrap();
        }
        // What it uses towards itself is the same as what it uses towards the internet.
        assert_eq!(own(all[0].ip), all);
    }

    #[test]
    fn nobody_outside_sees_an_address_behind_a_tunnel() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        let [near, usual] = [true, false].map(|is_near| Own {
            ip: ip("192.168.0.2"),
            is_near,
        });
        for other in [
            "10.0.0.9",
            "172.16.0.9",
            "192.168.7.9",
            "fd00::9",
            "fe80::9",
        ] {
            assert!(
                near.reaches(ip(other)) && usual.reaches(ip(other)),
                "{other}"
            );
        }
        for other in [
            "1.1.1.1",
            "100.64.0.9",
            "172.32.0.9",
            "198.18.0.1",
            "2606:4700::1",
        ] {
            assert!(
                !near.reaches(ip(other)) && usual.reaches(ip(other)),
                "{other}"
            );
        }
    }

    #[test]
    fn the_way_to_the_own_computer_is_the_shortest() {
        assert_eq!(
            towards(Ipv4Addr::LOCALHOST.into()),
            Some(Ipv4Addr::LOCALHOST.into())
        );
    }
}
