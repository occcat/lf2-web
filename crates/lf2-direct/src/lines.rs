//! The lines to all the others, in a thread of their own. This is `openDirect` of `web/direct.js`.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mio::{Events, Poll, Token, Waker};

use crate::link::{Happening, Link};
use crate::words::{encode, Ear, Word};
use crate::{names, Kind, Relay, Via, THREAD};

/// Of two players one calls, and calls again if there is no way after so long. Every call is a new
/// connection, since what was said about the last one may be lost.
const PATIENCE: [Duration; 4] = [
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(32),
];
/// Somebody who was heard of so long ago is still there.
pub const FRESH: Duration = Duration::from_secs(2);
/// Nobody calls again so soon.
const LEAST_BETWEEN_CALLS: Duration = Duration::from_millis(200);
/// What the other side says about a call that has not come yet.
const MOST_EARLY: usize = 64;
/// A browser has one name for each kind of address. Names that do not exist take a while.
const MOST_LOOKUPS: usize = 4;
/// How many packets are read before others have their turn.
const PACKETS: usize = 256;
/// The other side can call as often as it likes.
const MOST_NOTED: usize = 20;
const WAKER: Token = Token(0);

/// The other end, and who of the two calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Line {
    pub peer: u64,
    /// This side calls, and the other one waits for that.
    pub calls: bool,
}

/// What the lines have to tell.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// The other side has to hear this, by way of the relay. It may get lost.
    Say(Line, String),
    Open(Line),
    /// Nothing that was sent before will be answered. There may be another connection later.
    Closed(Line),
    Text(Line, String),
    Bytes(Line, Vec<u8>),
    /// What [`Lines::answer`] was given is on its way, or nobody wants it any more.
    Answered(Line),
}

/// How many messages, and how many bytes in them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub messages: u64,
    pub bytes: u64,
}

impl Tally {
    pub fn add(&mut self, bytes: usize) {
        self.messages += 1;
        self.bytes += bytes as u64;
    }
}

/// How things are on a line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Way {
    /// Something can be sent.
    pub is_open: bool,
    /// When something came from the other side last.
    pub heard: Option<Instant>,
    /// How long it took until there was a connection, for each call. There may have been none.
    pub calls: Vec<Option<Duration>>,
    /// What is known of the last connection that there was.
    pub via: Option<Via>,
    pub trip: Option<Duration>,
    /// What came and what went, of the datagrams or the answers.
    pub got: Tally,
    pub sent: Tally,
}

impl Way {
    /// Something has come a moment ago.
    pub fn is_fresh(&self) -> bool {
        self.is_open && self.heard.is_some_and(|heard| heard.elapsed() < FRESH)
    }
}

type Ways = Arc<Mutex<HashMap<Line, Way>>>;

/// Nothing in here can break halfway.
fn lock(ways: &Ways) -> MutexGuard<'_, HashMap<Line, Way>> {
    ways.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Wish {
    Open(Line, u64),
    Close(Line),
    Hear(Line, String),
    /// What a name in that call stands for, as the other side would have said it.
    Found(Line, u64, Vec<String>),
    Again(Line),
    Text(Line, String),
    Datagram(Line, Vec<u8>),
    Answer(Line, u32, Vec<u8>),
    Stop(Line),
    End,
}

/// Lines to the others. They are closed when this is dropped.
pub struct Lines {
    wishes: Sender<Wish>,
    waker: Arc<Waker>,
    ways: Ways,
    thread: Option<JoinHandle<()>>,
}

impl Lines {
    /// `news` is called in the thread of the lines and must not wait for anything.
    pub fn start(
        kind: Kind,
        relay: Relay,
        news: impl FnMut(News) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_with(kind, relay, names::look_up, news)
    }

    fn start_with(
        kind: Kind,
        relay: Relay,
        look_up: fn(&str) -> Vec<IpAddr>,
        news: impl FnMut(News) + Send + 'static,
    ) -> io::Result<Self> {
        let poll = Poll::new()?;
        let waker = Arc::new(Waker::new(poll.registry(), WAKER)?);
        let (wishes, heard) = channel();
        let ways = Ways::default();
        let mut board = Board {
            kind,
            poll,
            wishes: heard,
            own: (wishes.clone(), Arc::clone(&waker)),
            news,
            relay,
            look_up,
            ends: HashMap::new(),
            ways: Arc::clone(&ways),
            sockets: HashMap::new(),
            unread: Vec::new(),
            last_token: WAKER.0,
        };
        let thread = std::thread::Builder::new().name(THREAD.into());
        let thread = thread.spawn(move || {
            // What others send ends up in here. If that finds a mistake, only these ways are lost.
            let lasted = catch_unwind(AssertUnwindSafe(|| board.run()));
            if lasted.is_err() {
                board.give_up();
            }
        })?;
        Ok(Self {
            wishes,
            waker,
            ways,
            thread: Some(thread),
        })
    }

    fn wish(&self, wish: Wish) {
        if self.wishes.send(wish).is_ok() {
            let _ = self.waker.wake();
        }
    }

    /// How things are on a line that was opened.
    pub fn way(&self, line: Line) -> Option<Way> {
        lock(&self.ways).get(&line).cloned()
    }

    /// Calls the other side, or takes its calls from now on. `turn` counts the calls before this.
    pub fn open(&self, line: Line, turn: u64) {
        lock(&self.ways).insert(line, Way::default());
        self.wish(Wish::Open(line, turn));
    }

    /// Without any [`News::Closed`].
    pub fn close(&self, line: Line) {
        lock(&self.ways).remove(&line);
        self.wish(Wish::Close(line));
    }

    /// The other side said this.
    pub fn hear(&self, line: Line, text: String) {
        self.wish(Wish::Hear(line, text));
    }

    /// The other side is back in the room, or this one is. What was said in the meantime is lost.
    pub fn again(&self, line: Line) {
        self.wish(Wish::Again(line));
    }

    pub fn text(&self, line: Line, text: String) {
        self.wish(Wish::Text(line, text));
    }

    /// It gets lost if there is no way, or too much on it.
    pub fn datagram(&self, line: Line, bytes: Vec<u8>) {
        self.wish(Wish::Datagram(line, bytes));
    }

    /// Answers request `n` with `content`, in place of an earlier answer.
    pub fn answer(&self, line: Line, n: u32, content: Vec<u8>) {
        self.wish(Wish::Answer(line, n, content));
    }

    /// Nobody wants the rest of the answer.
    pub fn stop(&self, line: Line) {
        self.wish(Wish::Stop(line));
    }

    /// Closes the lines, after everything that was asked for so far. Nothing of what [`Self::way`]
    /// says changes any more.
    pub fn finish(&mut self) {
        self.wish(Wish::End);
        // The others should hear of it even if the program ends now. The last one to let go may be
        // the thread itself.
        let thread = self.thread.take();
        if let Some(thread) = thread.filter(|t| t.thread().id() != std::thread::current().id()) {
            let _ = thread.join();
        }
    }
}

impl Drop for Lines {
    fn drop(&mut self) {
        self.finish();
    }
}

/// This end of a line.
struct End {
    /// The last call.
    turn: u64,
    /// How often this side has called without success, and when it does again.
    tries: usize,
    call_at: Option<Instant>,
    /// When the last connection began.
    connected: Instant,
    /// When the other side called last.
    called: Option<Instant>,
    ear: Ear,
    /// Addresses may be here before the connection knows whom it is for.
    early: Vec<(u64, String)>,
    /// How many names of the other side are being looked up.
    lookups: usize,
    link: Option<Link>,
}

struct Board<F> {
    kind: Kind,
    poll: Poll,
    wishes: Receiver<Wish>,
    /// For those who look something up.
    own: (Sender<Wish>, Arc<Waker>),
    news: F,
    relay: Relay,
    look_up: fn(&str) -> Vec<IpAddr>,
    ends: HashMap<Line, End>,
    ways: Ways,
    /// Whose sockets they are.
    sockets: HashMap<Token, Line>,
    /// There may be more to read from these, of which the system does not tell again.
    unread: Vec<Token>,
    last_token: usize,
}

impl<F: FnMut(News)> Board<F> {
    fn run(&mut self) {
        let mut events = Events::with_capacity(64);
        loop {
            let wait = self.next();
            match self.poll.poll(&mut events, wait) {
                Err(err) if err.kind() != io::ErrorKind::Interrupted => return,
                _ => {}
            }
            loop {
                match self.wishes.try_recv() {
                    Ok(Wish::End) | Err(TryRecvError::Disconnected) => {
                        let links = self.ends.drain().filter_map(|(_, end)| end.link);
                        return links.for_each(Link::close);
                    }
                    Ok(wish) => self.fulfil(wish),
                    Err(TryRecvError::Empty) => break,
                }
            }
            let mut ready = std::mem::take(&mut self.unread);
            let others = events.iter().map(|event| event.token());
            ready.extend(others.filter(|token| *token != WAKER));
            ready.sort_unstable();
            ready.dedup();
            for token in ready {
                self.read(token);
            }
            self.pass_time();
        }
    }

    fn give_up(&mut self) {
        self.ends.clear();
        let lines: Vec<Line> = lock(&self.ways).drain().map(|(line, _)| line).collect();
        for line in lines {
            (self.news)(News::Closed(line));
        }
    }

    /// Changes what others see of the line.
    fn note(&self, line: Line, change: impl FnOnce(&mut Way)) {
        if let Some(way) = lock(&self.ways).get_mut(&line) {
            change(way);
        }
    }

    /// How long nothing will happen unless somebody else does something.
    fn next(&self) -> Option<Duration> {
        if !self.unread.is_empty() {
            return Some(Duration::ZERO);
        }
        let times = self.ends.values().flat_map(|end| {
            let link = end.link.as_ref().map(Link::next);
            link.into_iter().chain(end.call_at)
        });
        let next = times.min()?;
        Some(next.saturating_duration_since(Instant::now()))
    }

    fn fulfil(&mut self, wish: Wish) {
        match wish {
            Wish::Open(line, turn) => {
                self.close(line);
                let end = End {
                    turn,
                    tries: 0,
                    call_at: None,
                    connected: Instant::now(),
                    called: None,
                    ear: Ear::default(),
                    early: Vec::new(),
                    lookups: 0,
                    link: None,
                };
                self.ends.insert(line, end);
                // The line may have been closed again by now, and nobody looks at it any more.
                self.note(line, |way| *way = Way::default());
                if line.calls {
                    self.call(line);
                }
            }
            Wish::Close(line) => self.close(line),
            Wish::Hear(line, text) => {
                let end = self.ends.get_mut(&line);
                if let Some((turn, word)) = end.and_then(|end| end.ear.hear(&text)) {
                    self.take(line, turn, word);
                }
            }
            Wish::Found(line, turn, addresses) => {
                if let Some(end) = self.ends.get_mut(&line) {
                    end.lookups = end.lookups.saturating_sub(1);
                }
                for address in addresses {
                    self.take(line, turn, Word::Candidate(address));
                }
            }
            Wish::Again(line) => {
                let Some(end) = self.ends.get_mut(&line).filter(|_| line.calls) else {
                    return;
                };
                let is_fresh = lock(&self.ways).get(&line).is_some_and(Way::is_fresh);
                if !is_fresh {
                    (end.tries, end.call_at) = (0, None);
                    self.call(line);
                }
            }
            Wish::Text(line, text) => self.with_link(line, |link| link.send_text(&text)),
            Wish::Datagram(line, bytes) => {
                let mut is_sent = false;
                self.with_link(line, |link| is_sent = link.send_datagram(&bytes));
                if is_sent {
                    self.note(line, |way| way.sent.add(bytes.len()));
                }
            }
            Wish::Answer(line, n, content) => {
                self.note(line, |way| way.sent.add(content.len()));
                self.with_link(line, |link| link.send_answer(n, content));
            }
            Wish::Stop(line) => self.with_link(line, Link::stop_answer),
            Wish::End => {}
        }
    }

    fn with_link(&mut self, line: Line, work: impl FnOnce(&mut Link)) {
        if let Some(link) = self.ends.get_mut(&line).and_then(|end| end.link.as_mut()) {
            work(link);
            self.report(line);
        }
    }

    fn close(&mut self, line: Line) {
        if let Some(link) = self.ends.remove(&line).and_then(|end| end.link) {
            self.hang_up(link);
        }
    }

    fn hang_up(&mut self, link: Link) {
        for token in link.tokens() {
            self.sockets.remove(&token);
        }
        link.close();
    }

    fn say(&mut self, line: Line, turn: u64, word: &Word) {
        for text in encode(turn, word) {
            (self.news)(News::Say(line, text));
        }
    }

    /// Takes a new connection into use in place of the one before.
    fn connect(&mut self, line: Line, turn: u64) -> Option<&mut Link> {
        let old = self.ends.get_mut(&line)?.link.take();
        if let Some(old) = old {
            self.hang_up(old);
            self.is_gone(line);
        }
        self.note(line, |way| {
            if way.calls.len() < MOST_NOTED {
                way.calls.push(None);
            }
        });
        let Self {
            poll,
            relay,
            sockets,
            last_token,
            ends,
            ..
        } = self;
        let token = || {
            *last_token += 1;
            let token = Token(*last_token);
            sockets.insert(token, line);
            token
        };
        let link = Link::new(*relay, poll.registry(), token, Instant::now());
        let end = ends.get_mut(&line)?;
        end.turn = turn;
        end.connected = Instant::now();
        Some(end.link.insert(link))
    }

    fn is_gone(&mut self, line: Line) {
        self.note(line, |way| way.is_open = false);
        (self.news)(News::Closed(line));
    }

    fn call(&mut self, line: Line) {
        self.call_later(line);
        let Some(turn) = self.ends.get(&line).map(|end| end.turn + 1) else {
            return;
        };
        let kind = self.kind;
        let offer = self.connect(line, turn).and_then(|link| link.offer(kind));
        if let Some(sdp) = offer {
            self.say(line, turn, &Word::Description(sdp));
        }
        self.report(line);
    }

    fn call_later(&mut self, line: Line) {
        let Some(end) = self.ends.get_mut(&line).filter(|_| line.calls) else {
            return;
        };
        if let (None, Some(pause)) = (end.call_at, PATIENCE.get(end.tries)) {
            end.call_at = Some(Instant::now() + *pause);
            end.tries += 1;
        }
    }

    /// The other side says something about the connection.
    fn take(&mut self, line: Line, turn: u64, word: Word) {
        let Some(end) = self.ends.get_mut(&line) else {
            return;
        };
        match word {
            Word::Candidate(address) if names::hidden(&address).is_some() => {
                if turn >= end.turn && end.lookups < MOST_LOOKUPS {
                    end.lookups += 1;
                    self.look_up(line, turn, address);
                }
            }
            Word::Candidate(address) => {
                let link = end.link.as_mut().filter(|link| link.is_described);
                match link.filter(|_| turn == end.turn) {
                    Some(link) => link.add_candidate(&address),
                    None if turn >= end.turn && end.early.len() < MOST_EARLY => {
                        end.early.push((turn, address));
                    }
                    None => {}
                }
            }
            Word::Description(sdp) if line.calls => {
                let link = end.link.as_mut().filter(|link| !link.is_described);
                if let Some(link) = link.filter(|_| turn == end.turn) {
                    if link.accepted(&sdp).is_some() {
                        self.add_early(line);
                    }
                }
            }
            Word::Description(sdp) => {
                let now = Instant::now();
                let is_soon = |called: Instant| now - called < LEAST_BETWEEN_CALLS;
                if turn <= end.turn || end.called.is_some_and(is_soon) {
                    return;
                }
                end.called = Some(now);
                let kind = self.kind;
                let answer = self
                    .connect(line, turn)
                    .and_then(|link| link.accept(kind, &sdp));
                if let Some(sdp) = answer {
                    self.add_early(line);
                    self.say(line, turn, &Word::Description(sdp));
                }
            }
        }
        self.report(line);
    }

    /// Finds the address behind the name in `candidate`, without waiting for it.
    fn look_up(&self, line: Line, turn: u64, candidate: String) {
        let ((wishes, waker), look_up) = (self.own.clone(), self.look_up);
        let thread = std::thread::Builder::new().name(THREAD.into());
        let _ = thread.spawn(move || {
            let Some(name) = names::hidden(&candidate) else {
                return;
            };
            let found = look_up(name).into_iter();
            let found = found.map(|ip| candidate.replacen(name, &ip.to_string(), 1));
            if wishes
                .send(Wish::Found(line, turn, found.collect()))
                .is_ok()
            {
                let _ = waker.wake();
            }
        });
    }

    fn add_early(&mut self, line: Line) {
        if let Some(end) = self.ends.get_mut(&line) {
            let early = std::mem::take(&mut end.early);
            let link = end.link.as_mut();
            let known = early.iter().filter(|(turn, _)| *turn == end.turn);
            if let Some(link) = link {
                known.for_each(|(_, address)| link.add_candidate(address));
            }
        }
    }

    fn read(&mut self, token: Token) {
        let Some(line) = self.sockets.get(&token).copied() else {
            return;
        };
        let Some(end) = self.ends.get_mut(&line) else {
            return;
        };
        let (turn, mut found) = (end.turn, Vec::new());
        if let Some(link) = end.link.as_mut() {
            if link.read(token, PACKETS, |address| found.push(address)) {
                self.unread.push(token);
            }
        }
        for address in found {
            self.say(line, turn, &Word::Candidate(address));
        }
        self.report(line);
    }

    fn pass_time(&mut self) {
        let now = Instant::now();
        let lines: Vec<Line> = self.ends.keys().copied().collect();
        for line in lines {
            let Some(end) = self.ends.get_mut(&line) else {
                continue;
            };
            if let Some(link) = end.link.as_mut().filter(|link| link.next() <= now) {
                link.pass_time(now);
                self.report(line);
            }
            let Some(end) = self.ends.get_mut(&line) else {
                continue;
            };
            if end.call_at.is_some_and(|at| at <= now) {
                end.call_at = None;
                let link = end.link.as_ref();
                if !link.is_some_and(|link| link.is_open && !link.is_broken) {
                    self.call(line);
                }
            }
        }
    }

    /// Tells what has happened to a link.
    fn report(&mut self, line: Line) {
        let Some(end) = self.ends.get_mut(&line) else {
            return;
        };
        let Some(link) = end.link.as_mut() else {
            return;
        };
        let (mut is_over, mut is_broken) = (false, false);
        let ways = &self.ways;
        let note = |change: &dyn Fn(&mut Way)| {
            if let Some(way) = lock(ways).get_mut(&line) {
                change(way);
            }
        };
        for happening in std::mem::take(&mut link.happened) {
            let news = match happening {
                Happening::Open => {
                    end.tries = 0;
                    let took = end.connected.elapsed();
                    note(&|way| {
                        way.is_open = true;
                        if let Some(last) = way.calls.last_mut() {
                            last.get_or_insert(took);
                        }
                    });
                    News::Open(line)
                }
                Happening::Text(text) => {
                    note(&|way| way.heard = Some(Instant::now()));
                    News::Text(line, text)
                }
                Happening::Bytes(bytes) => {
                    note(&|way| {
                        way.heard = Some(Instant::now());
                        way.got.add(bytes.len());
                    });
                    News::Bytes(line, bytes)
                }
                Happening::Trip(via, trip) => {
                    note(&|way| (way.via, way.trip) = (Some(via), Some(trip)));
                    continue;
                }
                Happening::Answered => News::Answered(line),
                Happening::Broken => {
                    is_broken = true;
                    continue;
                }
                Happening::Closed => {
                    is_over = true;
                    continue;
                }
            };
            (self.news)(news);
        }
        if is_over {
            if let Some(link) = end.link.take() {
                self.hang_up(link);
            }
            self.is_gone(line);
        }
        if is_over || is_broken {
            self.call_later(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;
    use crate::addresses;

    const NAME: &str = "0f3b2c1d-8a7e-4c55-9b1f-00aa11bb22cc.local";
    const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    /// Passes on what a side says as if it were a browser: no address is in the description, and
    /// those that it has are behind a name.
    fn hide(ear: &mut Ear, text: &str, mut hear: impl FnMut(String)) {
        let Some((turn, word)) = ear.hear(text) else {
            return;
        };
        let Word::Description(sdp) = word else {
            return;
        };
        let mark = "a=candidate:";
        let (named, rest): (Vec<&str>, Vec<&str>) = sdp
            .split_inclusive("\r\n")
            .partition(|l| l.starts_with(mark));
        let mut say = |word| encode(turn, &word).into_iter().for_each(&mut hear);
        say(Word::Description(rest.concat()));
        for line in named {
            let mut words: Vec<&str> = line.trim_end()[2..].split(' ').collect();
            words[4] = NAME;
            say(Word::Candidate(words.join(" ")));
        }
    }

    /// Whether two sides find each other that only know these names, if `look_up` knows them.
    fn do_meet(look_up: fn(&str) -> Vec<IpAddr>, patience: Duration) -> bool {
        let relay = Relay {
            ip: HERE,
            stun: None,
        };
        let line = |calls| Line { peer: 1, calls };
        let (tell, news) = channel();
        let lines = [true, false].map(|calls| {
            let tell = tell.clone();
            let tell = move |news| tell.send((calls, news)).unwrap_or_default();
            let lines = Lines::start_with(Kind::Datagrams, relay, look_up, tell).unwrap();
            lines.open(line(calls), 0);
            lines
        });
        let mut ears = [Ear::default(), Ear::default()];
        let end = Instant::now() + patience;
        while let Ok((calls, news)) = news.recv_timeout(end - Instant::now().min(end)) {
            let (from, to) = (usize::from(!calls), usize::from(calls));
            match news {
                News::Say(_, text) => {
                    hide(&mut ears[from], &text, |t| lines[to].hear(line(!calls), t));
                }
                News::Open(_) => return true,
                _ => {}
            }
        }
        false
    }

    #[test]
    fn addresses_behind_names_are_found() {
        let know = |name: &str| {
            assert_eq!(name, NAME);
            addresses::own(HERE).into_iter().map(|own| own.ip).collect()
        };
        assert!(do_meet(know, Duration::from_secs(20)));
        // They would not have met without.
        assert!(!do_meet(|_| Vec::new(), Duration::from_secs(2)));
    }

    #[test]
    fn nobody_keeps_this_computer_looking_for_names() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        let relay = Relay {
            ip: HERE,
            stun: None,
        };
        let look_up = |_: &str| {
            ASKED.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_secs(60));
            Vec::new()
        };
        let lines = Lines::start_with(Kind::Files, relay, look_up, |_| {}).unwrap();
        let line = Line {
            peer: 1,
            calls: false,
        };
        lines.open(line, 0);
        let said = format!("candidate:1 1 udp 9 {NAME} 5 typ host");
        for turn in 1..50 {
            for text in encode(turn, &Word::Candidate(said.clone())) {
                lines.hear(line, text);
            }
        }
        // It does not wait for them either.
        drop(lines);
        assert!(ASKED.load(Ordering::SeqCst) <= MOST_LOOKUPS);
    }
}
