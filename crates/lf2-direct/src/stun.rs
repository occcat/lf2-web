//! Asks the relay under which address this computer is seen from outside (RFC 5389).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
/// A question or an answer may get lost. After the last one this gives up.
const ASK_AFTER: [Duration; 5] = [
    Duration::ZERO,
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

/// One question, which is repeated until there is an answer.
pub struct Question {
    server: SocketAddr,
    id: [u8; 12],
    tries: usize,
    next: Option<Instant>,
}

impl Question {
    /// Nobody else has to be able to guess `id`.
    pub fn new(server: SocketAddr, id: [u8; 12], now: Instant) -> Self {
        Self {
            server,
            id,
            tries: 0,
            next: Some(now),
        }
    }

    /// When it has to be asked again.
    pub fn next(&self) -> Option<Instant> {
        self.next
    }

    /// What has to be sent now, and where.
    pub fn ask(&mut self, now: Instant) -> Option<([u8; 20], SocketAddr)> {
        self.next.filter(|next| *next <= now)?;
        self.tries += 1;
        self.next = ASK_AFTER.get(self.tries).map(|pause| now + *pause);
        let mut packet = [0; 20];
        packet[1] = 1; // A binding request without anything else in it.
        packet[4..8].copy_from_slice(&COOKIE);
        packet[8..].copy_from_slice(&self.id);
        Some((packet, self.server))
    }

    /// The address that the server saw, if `packet` from `source` is its answer.
    pub fn answer(&mut self, source: SocketAddr, packet: &[u8]) -> Option<SocketAddr> {
        let (head, mut rest) = packet.split_at_checked(20)?;
        let is_answer = source == self.server && head[..2] == [1, 1];
        if !is_answer || head[4..8] != COOKIE || head[8..] != self.id {
            return None;
        }
        self.next = None;
        while let Some((&[t0, t1, l0, l1], more)) = rest.split_first_chunk() {
            let length = usize::from(u16::from_be_bytes([l0, l1]));
            let value = more.get(..length)?;
            if [t0, t1] == [0, 0x20] {
                return self.read_address(value);
            }
            rest = more.get(length.next_multiple_of(4)..)?;
        }
        None
    }

    /// The address is mixed with the head of the packet.
    fn read_address(&self, value: &[u8]) -> Option<SocketAddr> {
        let (&[_, family, p0, p1], address) = value.split_first_chunk()?;
        let port = u16::from_be_bytes([p0 ^ COOKIE[0], p1 ^ COOKIE[1]]);
        let mask = COOKIE.iter().chain(&self.id);
        let mixed: Vec<u8> = address.iter().zip(mask).map(|(a, b)| a ^ b).collect();
        let ip = match family {
            1 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(mixed).ok()?)),
            2 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(mixed).ok()?)),
            _ => return None,
        };
        Some(SocketAddr::new(ip, port))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

    fn answer(attributes: &[u8]) -> Vec<u8> {
        let mut packet = vec![1, 1, 0, attributes.len() as u8];
        packet.extend_from_slice(&COOKIE);
        packet.extend_from_slice(&ID);
        packet.extend_from_slice(attributes);
        packet
    }

    #[test]
    fn the_server_says_what_it_saw() {
        let server: SocketAddr = "192.0.2.1:3478".parse().unwrap();
        let now = Instant::now();
        let mut question = Question::new(server, ID, now);
        let (packet, to) = question.ask(now).unwrap();
        assert_eq!(to, server);
        assert_eq!(packet[..8], [0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42]);
        assert_eq!(packet[8..], ID);
        assert_eq!(question.ask(now), None);

        // 203.0.113.9:4660 behind an attribute of five bytes that nobody knows.
        let mut attributes = vec![0x80, 0x22, 0, 5, b'r', b'e', b'l', b'a', b'y', 0, 0, 0];
        attributes.extend_from_slice(&[0, 0x20, 0, 8, 0, 1, 0x12 ^ 0x21, 0x34 ^ 0x12]);
        let ip = [203u8, 0, 113, 9].iter().zip(&COOKIE).map(|(a, b)| a ^ b);
        attributes.extend(ip);
        let packet = answer(&attributes);
        let stranger = "192.0.2.1:3479".parse().unwrap();
        assert_eq!(question.answer(stranger, &packet), None);
        let mut other = packet.clone();
        other[19] ^= 1;
        assert_eq!(question.answer(server, &other), None);
        assert!(question.next().is_some(), "it has not been answered yet");
        for length in 0..packet.len() {
            let mut question = Question::new(server, ID, now);
            assert_eq!(question.answer(server, &packet[..length]), None);
        }
        let seen = question.answer(server, &packet);
        assert_eq!(seen, Some("203.0.113.9:4660".parse().unwrap()));
        assert_eq!(question.next(), None);

        let mut v6 = vec![0, 0x20, 0, 20, 0, 2, 0x21, 0x12 ^ 1];
        v6.extend(COOKIE.iter().chain(&ID)); // The address is ::
        let seen = Question::new(server, ID, now).answer(server, &answer(&v6));
        assert_eq!(seen, Some("[::]:1".parse().unwrap()));
    }

    #[test]
    fn a_question_is_repeated_and_given_up() {
        let (server, mut now) = ("192.0.2.1:3478".parse().unwrap(), Instant::now());
        let begin = now;
        let mut question = Question::new(server, ID, now);
        let mut asked = 0;
        while let Some(next) = question.next() {
            now = next;
            assert!(question.ask(now).is_some());
            asked += 1;
        }
        assert_eq!(asked, ASK_AFTER.len());
        assert!(now - begin < Duration::from_secs(5));
    }
}
