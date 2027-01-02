//! The line to the relay of the online rooms: TCP, one JSON message in each line of UTF-8.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Where the relay listens for TCP unless it was told otherwise.
pub const DEFAULT_ROOM_PORT: u16 = 18767;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the last message may take to arrive, and the answer to come back.
const FINISH_TIMEOUT: Duration = Duration::from_millis(500);
/// The longest line of the relay is a part of the inputs of a match, about 11 KiB.
const MAX_LINE: u64 = 256 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    /// Messages can be sent from now on.
    Open,
    Message(Value),
    /// The line is gone, or it never came about. Nothing follows.
    Closed,
}

/// A line to the relay that does not make its user wait.
pub trait RoomLine {
    /// What happened since the last call, one event at a time.
    fn poll(&mut self) -> Option<LinkEvent>;

    /// Sends `message` if the line is open.
    fn send(&mut self, message: &Value);

    /// Where the other end is, as far as it is one with an address.
    fn peer(&self) -> Option<IpAddr> {
        None
    }

    /// Nothing more will be sent. Waits a moment until the other end has all of it.
    fn finish(&mut self) {}
}

/// `address` with the usual port of the relay, unless it names one.
pub fn with_default_port(address: &str) -> String {
    let address = address.trim();
    if address.parse::<SocketAddr>().is_ok() {
        return address.to_string();
    }
    match address.rsplit_once(':') {
        // An IPv6 address without brackets has no room for a port.
        Some((host, _)) if host.contains(':') && !host.starts_with('[') => {
            format!("[{address}]:{DEFAULT_ROOM_PORT}")
        }
        Some((_, port)) if port.parse::<u16>().is_ok() => address.to_string(),
        _ => format!("{address}:{DEFAULT_ROOM_PORT}"),
    }
}

/// The socket once it is connected, and whether its owner is gone.
#[derive(Default)]
struct Shared {
    stream: Option<TcpStream>,
    dropped: bool,
}

/// A TCP connection. A thread of its own connects and reads, so that the game goes on meanwhile.
pub struct TcpLine {
    events: Receiver<LinkEvent>,
    shared: Arc<Mutex<Shared>>,
}

impl TcpLine {
    /// Starts to connect to `address`, a host with or without a port.
    pub fn open(address: &str) -> Self {
        let (sender, events) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (address, theirs) = (with_default_port(address), Arc::clone(&shared));
        let spawned = std::thread::Builder::new()
            .name("lf2-room-line".into())
            .spawn({
                let sender = sender.clone();
                move || {
                    read_lines(&address, &theirs, &sender);
                    let _ = sender.send(LinkEvent::Closed);
                }
            });
        if spawned.is_err() {
            let _ = sender.send(LinkEvent::Closed);
        }
        Self { events, shared }
    }
}

fn connect(address: &str) -> Option<TcpStream> {
    let stream = address
        .to_socket_addrs()
        .ok()?
        .find_map(|addr| TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).ok())?;
    stream.set_nodelay(true).ok()?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).ok()?;
    Some(stream)
}

/// Connects and passes every line on until the connection ends or a line is not a message.
fn read_lines(address: &str, shared: &Mutex<Shared>, events: &Sender<LinkEvent>) {
    let Some(stream) = connect(address) else {
        return;
    };
    let Ok(reading) = stream.try_clone() else {
        return;
    };
    match shared.lock() {
        Ok(mut shared) if !shared.dropped => shared.stream = Some(stream),
        _ => return,
    }
    if events.send(LinkEvent::Open).is_err() {
        return;
    }
    let mut reader = BufReader::new(reading);
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = (&mut reader).take(MAX_LINE).read_until(b'\n', &mut line);
        if !matches!(read, Ok(1..)) || line.last() != Some(&b'\n') {
            return;
        }
        let Ok(message) = serde_json::from_slice(&line) else {
            return;
        };
        if events.send(LinkEvent::Message(message)).is_err() {
            return;
        }
    }
}

impl RoomLine for TcpLine {
    fn poll(&mut self) -> Option<LinkEvent> {
        self.events.try_recv().ok()
    }

    fn send(&mut self, message: &Value) {
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        let Some(stream) = shared.stream.as_mut() else {
            return;
        };
        let mut line = message.to_string();
        line.push('\n');
        if stream.write_all(line.as_bytes()).is_err() {
            // The reading thread notices and reports the end.
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn peer(&self) -> Option<IpAddr> {
        let shared = self.shared.lock().ok()?;
        let peer = shared.stream.as_ref()?.peer_addr().ok()?;
        Some(peer.ip().to_canonical())
    }

    fn finish(&mut self) {
        // If something of the relay is still on the way when the socket closes, that resets the
        // connection. The relay then gives up on it with what it has not read yet, and the seat of
        // somebody who left together with others would stay.
        if let Ok(shared) = self.shared.lock() {
            let Some(stream) = shared.stream.as_ref() else {
                return;
            };
            let _ = stream.shutdown(Shutdown::Write);
        }
        let until = Instant::now() + FINISH_TIMEOUT;
        let left = || until.saturating_duration_since(Instant::now());
        while !matches!(
            self.events.recv_timeout(left()),
            Ok(LinkEvent::Closed) | Err(_)
        ) {}
    }
}

impl Drop for TcpLine {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.dropped = true;
            if let Some(stream) = shared.stream.take() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use lf2_testkit::wait::poll_until;
    use serde_json::json;

    use super::*;

    #[test]
    fn the_port_of_the_relay_is_added_where_none_is_named() {
        for (typed, used) in [
            ("127.0.0.1", "127.0.0.1:18767"),
            (" lf2.example ", "lf2.example:18767"),
            ("lf2.example:80", "lf2.example:80"),
            ("10.0.0.2:18999", "10.0.0.2:18999"),
            ("::1", "[::1]:18767"),
            ("[::1]:9", "[::1]:9"),
            ("host:", "host::18767"),
        ] {
            assert_eq!(with_default_port(typed), used);
        }
    }

    #[test]
    fn messages_travel_as_lines_in_both_directions() {
        let relay = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut line = TcpLine::open(&relay.local_addr().unwrap().to_string());
        let (mut socket, _) = relay.accept().unwrap();
        let event = |line: &mut TcpLine| poll_until("an event", || line.poll());
        assert_eq!(event(&mut line), LinkEvent::Open);

        socket
            .write_all(
                "{\"type\":\"pong\",\"time\":7}\n{\"type\":\"room\",\"name\":\"\u{961f}\"}\n"
                    .as_bytes(),
            )
            .unwrap();
        let pong = json!({"type": "pong", "time": 7});
        assert_eq!(event(&mut line), LinkEvent::Message(pong));
        let room = json!({"type": "room", "name": "\u{961f}"});
        assert_eq!(event(&mut line), LinkEvent::Message(room));

        line.send(&json!({"type": "ping", "time": 1}));
        line.send(&json!({"type": "leave"}));
        let mut received = BufReader::new(socket.try_clone().unwrap()).lines();
        assert_eq!(
            received.next().unwrap().unwrap(),
            r#"{"time":1,"type":"ping"}"#
        );
        assert_eq!(received.next().unwrap().unwrap(), r#"{"type":"leave"}"#);

        // What is not a message ends the line.
        socket.write_all(b"not a message\n").unwrap();
        assert_eq!(event(&mut line), LinkEvent::Closed);
    }

    #[test]
    fn nobody_at_the_address_closes_the_line() {
        let free = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let mut line = TcpLine::open(&free.to_string());
        assert_eq!(poll_until("the end", || line.poll()), LinkEvent::Closed);
        line.send(&json!({"type": "ping"}));
    }

    #[test]
    fn the_relay_sees_the_end_when_the_line_is_dropped() {
        let relay = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut line = TcpLine::open(&relay.local_addr().unwrap().to_string());
        let (socket, _) = relay.accept().unwrap();
        assert_eq!(poll_until("an event", || line.poll()), LinkEvent::Open);
        drop(line);
        let mut rest = String::new();
        assert_eq!(BufReader::new(socket).read_line(&mut rest).unwrap(), 0);
    }

    #[test]
    fn the_last_message_arrives_although_the_relay_is_still_talking() {
        let relay = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut line = TcpLine::open(&relay.local_addr().unwrap().to_string());
        let (mut socket, _) = relay.accept().unwrap();
        assert_eq!(poll_until("an event", || line.poll()), LinkEvent::Open);
        // Like the relay, this gives up on a line that it cannot write to, whatever has come by then.
        let relay = std::thread::spawn(move || {
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(30));
                socket.write_all(b"{\"type\":\"room\"}\n")?;
            }
            let mut last = String::new();
            BufReader::new(socket).read_line(&mut last).map(|_| last)
        });
        line.send(&json!({"type": "leave"}));
        line.finish();
        drop(line);
        assert_eq!(relay.join().unwrap().unwrap(), "{\"type\":\"leave\"}\n");
    }
}
