//! Files straight from one player to another while nobody plays. This is `openNear` of
//! `web/direct.js`. The relay has them as well, but it is much slower. During a match this has to be
//! closed, because the match needs the line more.
//!
//! Whoever takes files calls whoever gives them. Two players may do both, and then have two
//! connections.

use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind, Read};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::lines::{Line, Lines, News, Way};
use crate::{Kind, Relay, THREAD};

/// The relay has to do if there is less than this in so much time of waiting. Somebody may have to
/// get the files from a slow disk first.
const SPAN: Duration = Duration::from_secs(10);
const LEAST_IN_SPAN: usize = 640 << 10;
/// More than a room has seats.
const MOST_GIVERS: usize = 8;
/// Nobody asks for more at once.
const MOST: usize = 16 << 20;

/// An answer to somebody who takes files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Given {
    pub content: Vec<u8>,
    /// How many bytes of it are those of files.
    pub files: usize,
}

/// What this computer has for the others. None of this may take long, apart from the answer.
pub trait Giver: Send + Sync {
    /// Whether there is anything for them.
    fn gives(&self) -> bool;

    /// What the relay would get for this request, of which nobody has looked at a word yet. This is
    /// called in a thread of its own. Nothing is as good an answer as any.
    fn answer(&self, request: &Value) -> Given;

    /// So many bytes of files have gone out.
    fn gave(&self, files: usize);

    /// A way is gone that there was, in either direction.
    fn closed(&self, line: Line, way: &Way);
}

/// Ways to the others, by the `id` that the relay gives them. They are closed when this is dropped.
pub struct Near(Arc<Shared>);

/// The same for a thread that takes files. It does not keep the ways open.
#[derive(Clone)]
pub struct Taker(Weak<Shared>);

struct Shared {
    span: Duration,
    lines: OnceLock<Lines>,
    giver: Arc<dyn Giver>,
    signal: Box<dyn Fn(u64, String) + Send + Sync>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    takers: HashMap<u64, Taking>,
    givers: HashMap<u64, Giving>,
    /// What each of the others can have, in the order of the seats.
    wanted: Vec<(u64, Vec<String>)>,
    /// These are not called again.
    slow: HashSet<u64>,
    last: u32,
    jobs: u64,
}

/// This computer takes files from somebody.
#[derive(Default)]
struct Taking {
    asked: Option<Asked>,
    /// All the time spent on waiting for this player, and what came of it.
    waited: Duration,
    got: usize,
}

struct Asked {
    n: u32,
    /// What is missing of the answer, once that has begun.
    left: Option<usize>,
    answer: Sender<Part>,
}

enum Part {
    Length(usize),
    Bytes(Vec<u8>),
}

/// This computer gives files to somebody.
#[derive(Default)]
struct Giving {
    job: Option<Job>,
    /// Nobody waits for two answers, so a new request ends the one before. It has to wait until
    /// that one has come to its end: there is only one thing to do at a time.
    next: Option<(u32, Value)>,
}

struct Job {
    number: u64,
    n: u32,
    is_called_off: bool,
    /// How many bytes of files it is, once it is on its way.
    sending: Option<usize>,
}

impl Near {
    /// `signal` passes a text on to somebody by way of the relay, where it goes to [`Self::hear`].
    /// It must not wait for anything.
    pub fn start(
        relay: Relay,
        giver: impl Giver + 'static,
        signal: impl Fn(u64, String) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::start_with(SPAN, relay, giver, signal)
    }

    fn start_with(
        span: Duration,
        relay: Relay,
        giver: impl Giver + 'static,
        signal: impl Fn(u64, String) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            span,
            lines: OnceLock::new(),
            giver: Arc::new(giver),
            signal: Box::new(signal),
            state: Mutex::default(),
        });
        let theirs = Arc::downgrade(&shared);
        let lines = Lines::start(Kind::Files, relay, move |news| {
            if let Some(shared) = theirs.upgrade() {
                shared.take(news);
            }
        });
        let _ = shared.lines.set(lines?);
        Ok(Self(shared))
    }

    pub fn taker(&self) -> Taker {
        Taker(Arc::downgrade(&self.0))
    }

    /// `present` are all in the room who can do this, and `wanted` those of them who have what this
    /// computer needs, with what they have of it.
    pub fn meet(&self, present: &[u64], wanted: &[(u64, Vec<String>)]) {
        let mut state = self.0.state();
        let is_wanted = |id: &u64| wanted.iter().any(|(wanted, _)| wanted == id);
        let takers = state.takers.keys().filter(|id| !is_wanted(id));
        let takers: Vec<Line> = takers.map(|id| taking(*id)).collect();
        let givers = state.givers.keys().filter(|id| !present.contains(id));
        let givers: Vec<Line> = givers.map(|id| giving(*id)).collect();
        for line in takers.into_iter().chain(givers) {
            self.0.close(&mut state, line);
        }
        for (id, _) in wanted {
            if !state.slow.contains(id) && !state.takers.contains_key(id) {
                state.takers.insert(*id, Taking::default());
                // Whoever has started again calls with a higher number than before.
                let now = std::time::SystemTime::UNIX_EPOCH.elapsed();
                let turn = now.map_or(0, |now| now.as_millis() as u64);
                self.0.lines(|lines| lines.open(taking(*id), turn));
            }
        }
        state.wanted = wanted.to_vec();
    }

    /// Somebody in the room said `text`. The letter in front says whether they take or give.
    pub fn hear(&self, id: u64, text: &str) {
        let mut letters = text.chars();
        let (who, rest) = (letters.next(), letters.as_str().to_owned());
        let mut state = self.0.state();
        match who {
            Some('g') if state.takers.contains_key(&id) => {
                self.0.lines(|lines| lines.hear(taking(id), rest));
            }
            Some('t') => {
                let is_known = state.givers.contains_key(&id);
                let is_full = state.givers.len() >= MOST_GIVERS;
                if !is_known && (is_full || !self.0.giver.gives()) {
                    return;
                }
                if !is_known {
                    state.givers.insert(id, Giving::default());
                    self.0.lines(|lines| lines.open(giving(id), 0));
                }
                self.0.lines(|lines| lines.hear(giving(id), rest));
            }
            _ => {}
        }
    }

    /// Somebody is back in the room, or this computer is.
    pub fn again(&self, id: u64) {
        let mut state = self.0.state();
        state.slow.remove(&id);
        if state.takers.contains_key(&id) {
            self.0.lines(|lines| lines.again(taking(id)));
        }
    }

    /// How things are with somebody whose files this computer takes.
    pub fn way(&self, id: u64) -> Option<Way> {
        self.0.way(taking(id))
    }

    /// Whether files can go straight to or from somebody.
    pub fn is_open(&self, id: u64) -> bool {
        let mut ways = [taking(id), giving(id)].into_iter();
        ways.any(|line| self.0.way(line).is_some_and(|way| way.is_open))
    }
}

impl Drop for Near {
    fn drop(&mut self) {
        self.meet(&[], &[]);
    }
}

fn taking(id: u64) -> Line {
    Line {
        peer: id,
        calls: true,
    }
}

fn giving(id: u64) -> Line {
    Line {
        peer: id,
        calls: false,
    }
}

impl Taker {
    /// How things are with all those whose files this computer takes.
    pub fn ways(&self) -> Vec<(Line, Way)> {
        let Some(shared) = self.0.upgrade() else {
            return Vec::new();
        };
        let ids: Vec<u64> = shared.state().takers.keys().copied().collect();
        let ways = ids.into_iter().map(taking);
        ways.filter_map(|line| Some((line, shared.way(line)?)))
            .collect()
    }

    /// Asks somebody who has `of`, to whom there is a way, and who is not among `except`. There is
    /// nothing if nobody is there or has an answer. Then the relay has to do.
    pub fn ask(&self, of: &str, except: &[u64], request: &Value) -> Option<Answer> {
        let shared = self.0.upgrade()?;
        let mut state = shared.state();
        let has = |(id, sets): &&(u64, Vec<String>)| {
            let is_open = || shared.way(taking(*id)).is_some_and(|way| way.is_open);
            !except.contains(id) && sets.iter().any(|set| set == of) && is_open()
        };
        let id = state.wanted.iter().find(has)?.0;
        state.last = state.last.wrapping_add(1).max(1);
        let n = state.last;
        let (answer, parts) = channel();
        let asked = Asked {
            n,
            left: None,
            answer,
        };
        // Nobody asks for two things at once, so there is no other one before this.
        state.takers.get_mut(&id)?.asked = Some(asked);
        drop(state);
        let mut request = request.clone();
        request["n"] = n.into();
        shared.lines(|lines| lines.text(taking(id), request.to_string()));
        let look_every = shared.span / 4;
        drop(shared);
        let mut answer = Answer {
            from: id,
            length: 0,
            shared: Weak::clone(&self.0),
            n,
            left: 0,
            parts,
            look_every,
            piece: Vec::new(),
            at: 0,
        };
        match answer.wait() {
            Ok(Part::Length(length @ 1..)) => {
                (answer.length, answer.left) = (length, length);
                Some(answer)
            }
            _ => None,
        }
    }
}

/// What somebody gives. Dropping it says that nobody wants the rest.
pub struct Answer {
    /// Who gives it.
    pub from: u64,
    pub length: usize,
    shared: Weak<Shared>,
    n: u32,
    left: usize,
    parts: Receiver<Part>,
    look_every: Duration,
    piece: Vec<u8>,
    at: usize,
}

impl Answer {
    /// Looks at all the time spent on waiting for this player, since most answers do not take long.
    fn wait(&self) -> io::Result<Part> {
        let gone = || io::Error::from(ErrorKind::ConnectionAborted);
        loop {
            let began = Instant::now();
            let part = self.parts.recv_timeout(self.look_every);
            let shared = self.shared.upgrade().ok_or_else(gone)?;
            let mut state = shared.state();
            let taking = state.takers.get_mut(&self.from).ok_or_else(gone)?;
            taking.waited += began.elapsed();
            if let Ok(Part::Bytes(bytes)) = &part {
                taking.got += bytes.len();
            }
            if taking.waited >= shared.span {
                let least = LEAST_IN_SPAN as f64 * taking.waited.div_duration_f64(shared.span);
                let is_enough = taking.got as f64 >= least;
                (taking.waited, taking.got) = (Duration::ZERO, 0);
                if !is_enough {
                    state.slow.insert(self.from);
                    shared.close(&mut state, self::taking(self.from));
                    return Err(ErrorKind::TimedOut.into());
                }
            }
            match part {
                Ok(part) => return Ok(part),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(gone()),
            }
        }
    }
}

impl Read for Answer {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.at == self.piece.len() && self.left > 0 {
            if let Part::Bytes(piece) = self.wait()? {
                self.left -= piece.len();
                (self.piece, self.at) = (piece, 0);
            }
        }
        let read = (&self.piece[self.at..]).read(buffer)?;
        self.at += read;
        Ok(read)
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let mut state = shared.state();
        let Some(taking) = state.takers.get_mut(&self.from) else {
            return;
        };
        if taking.asked.take_if(|asked| asked.n == self.n).is_some() {
            shared.stop(self.from, self.n);
        }
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lines(&self, work: impl FnOnce(&Lines)) {
        if let Some(lines) = self.lines.get() {
            work(lines);
        }
    }

    fn way(&self, line: Line) -> Option<Way> {
        self.lines.get()?.way(line)
    }

    fn close(&self, state: &mut State, line: Line) {
        if let Some(way) = self.way(line).filter(|way| way.is_open) {
            self.giver.closed(line, &way);
        }
        if line.calls {
            state.takers.remove(&line.peer);
        } else {
            state.givers.remove(&line.peer);
        }
        self.lines(|lines| lines.close(line));
    }

    fn stop(&self, id: u64, n: u32) {
        let text = json!({"n": n, "stop": true}).to_string();
        self.lines(|lines| lines.text(taking(id), text));
    }

    fn take(self: &Arc<Self>, news: News) {
        match news {
            News::Say(line, text) => {
                let who = if line.calls { 't' } else { 'g' };
                (self.signal)(line.peer, format!("{who}{text}"));
            }
            News::Open(_) => {}
            News::Closed(line) => {
                if let Some(way) = self.way(line) {
                    self.giver.closed(line, &way);
                }
                let mut state = self.state();
                if let Some(taking) = state.takers.get_mut(&line.peer).filter(|_| line.calls) {
                    taking.asked = None;
                }
                if let Some(giving) = state.givers.get_mut(&line.peer).filter(|_| !line.calls) {
                    *giving = Giving::default();
                }
            }
            News::Text(line, text) => {
                let Ok(message) = serde_json::from_str::<Value>(&text) else {
                    return;
                };
                if line.calls {
                    self.begin(line.peer, &message);
                } else {
                    self.heed(line.peer, message);
                }
            }
            News::Bytes(line, bytes) if line.calls => self.add(line.peer, bytes),
            News::Bytes(..) => {}
            News::Answered(line) => self.sent(line.peer),
        }
    }

    /// An answer has to begin with its length.
    fn begin(&self, id: u64, head: &Value) {
        let mut state = self.state();
        let Some(taking) = state.takers.get_mut(&id) else {
            return;
        };
        let Some(asked) = taking.asked.as_mut() else {
            return;
        };
        let length = head["length"].as_u64();
        let length = length.filter(|_| head["n"] == asked.n && asked.left.is_none());
        let Some(length) = length.and_then(|length| usize::try_from(length).ok()) else {
            return;
        };
        if length > MOST {
            self.stop(id, asked.n);
            taking.asked = None; // More than anybody has asked for.
            return;
        }
        let _ = asked.answer.send(Part::Length(length));
        asked.left = Some(length);
        if length == 0 {
            taking.asked = None;
        }
    }

    fn add(&self, id: u64, mut piece: Vec<u8>) {
        let mut state = self.state();
        let Some(taking) = state.takers.get_mut(&id) else {
            return;
        };
        let Some(asked) = taking.asked.as_mut() else {
            return;
        };
        let (Some(left), Some((n, bytes))) = (asked.left, piece.split_first_chunk()) else {
            return;
        };
        if *n != asked.n.to_be_bytes() {
            return; // It belongs to an answer that nobody wants any more.
        }
        let Some(left) = left.checked_sub(bytes.len()) else {
            self.stop(id, asked.n);
            taking.asked = None; // More than announced.
            return;
        };
        piece.drain(..4);
        let _ = asked.answer.send(Part::Bytes(piece));
        asked.left = Some(left);
        if left == 0 {
            taking.asked = None;
        }
    }

    /// Somebody wants something, or does not want it any more.
    fn heed(self: &Arc<Self>, id: u64, request: Value) {
        let n = request["n"].as_u64().and_then(|n| u32::try_from(n).ok());
        let Some(n) = n.filter(|n| *n > 0) else {
            return;
        };
        let mut state = self.state();
        let Some(giving) = state.givers.get_mut(&id) else {
            return;
        };
        if request["stop"] == true {
            giving.next.take_if(|(next, _)| *next == n);
            if giving.job.as_ref().is_none_or(|job| job.n != n) {
                return;
            }
        } else {
            giving.next = Some((n, request));
        }
        match giving.job.as_mut() {
            Some(job) => {
                job.is_called_off = true;
                if job.sending.is_some() {
                    self.lines(|lines| lines.stop(self::giving(id)));
                }
            }
            None => self.work(&mut state, id),
        }
    }

    /// Begins with the next request of somebody.
    fn work(self: &Arc<Self>, state: &mut State, id: u64) {
        let Some(giving) = state.givers.get_mut(&id) else {
            return;
        };
        let Some((n, request)) = giving.next.take() else {
            return;
        };
        state.jobs += 1;
        let number = state.jobs;
        giving.job = Some(Job {
            number,
            n,
            is_called_off: false,
            sending: None,
        });
        let (shared, giver) = (Arc::downgrade(self), Arc::clone(&self.giver));
        let thread = std::thread::Builder::new().name(format!("{THREAD}-give"));
        let spawned = thread.spawn(move || {
            // Whoever asks may say anything.
            let found = catch_unwind(AssertUnwindSafe(|| giver.answer(&request)));
            if let Some(shared) = shared.upgrade() {
                shared.give(id, number, found.unwrap_or_default());
            }
        });
        if spawned.is_err() {
            giving.job = None; // The other side does not wait for ever.
        }
    }

    fn give(self: &Arc<Self>, id: u64, number: u64, given: Given) {
        let mut state = self.state();
        let giving = state.givers.get_mut(&id);
        // The connection may have been closed in the meantime.
        let Some(giving) = giving.filter(|giving| {
            let job = giving.job.as_ref();
            job.is_some_and(|job| job.number == number)
        }) else {
            return;
        };
        match giving.job.as_mut() {
            Some(job) if !job.is_called_off => {
                job.sending = Some(given.files);
                let n = job.n;
                self.lines(|lines| lines.answer(self::giving(id), n, given.content));
            }
            _ => {
                giving.job = None;
                self.work(&mut state, id);
            }
        }
    }

    fn sent(self: &Arc<Self>, id: u64) {
        let mut state = self.state();
        let Some(giving) = state.givers.get_mut(&id) else {
            return;
        };
        if let Some(job) = giving.job.take_if(|job| job.sending.is_some()) {
            if let Some(files) = job.sending.filter(|_| !job.is_called_off) {
                self.giver.gave(files);
            }
            self.work(&mut state, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use lf2_testkit::wait::poll_until;

    use super::*;

    const RELAY: Relay = Relay {
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        stun: None,
    };
    /// What each of the two is called.
    const TAKER: u64 = 3;
    const GIVER: u64 = 8;

    /// Gives as many bytes as the request says, after so many milliseconds.
    struct Shelf {
        gives: bool,
        log: Arc<Log>,
    }

    #[derive(Default)]
    struct Log {
        asked: AtomicUsize,
        gave: AtomicUsize,
        closed: Mutex<Vec<Line>>,
    }

    fn content(length: usize) -> Vec<u8> {
        (0..length).map(|i| (i % 253) as u8).collect()
    }

    impl Giver for Shelf {
        fn gives(&self) -> bool {
            self.gives
        }

        fn answer(&self, request: &Value) -> Given {
            self.log.asked.fetch_add(1, Ordering::Relaxed);
            assert!(request["panic"].is_null());
            let pause = request["pause"].as_u64().unwrap_or(0);
            std::thread::sleep(Duration::from_millis(pause));
            let files = request["bytes"].as_u64().unwrap_or(0) as usize;
            Given {
                content: content(files),
                files,
            }
        }

        fn gave(&self, files: usize) {
            self.log.gave.fetch_add(files, Ordering::Relaxed);
        }

        fn closed(&self, line: Line, way: &Way) {
            assert!(way.calls.iter().any(Option::is_some));
            self.log.closed.lock().unwrap().push(line);
        }
    }

    type Said = Receiver<(u64, String)>;

    fn near(gives: bool, span: Duration) -> (Near, Said, Arc<Log>) {
        let (say, said) = channel();
        let log = Arc::new(Log::default());
        let shelf = Shelf {
            gives,
            log: Arc::clone(&log),
        };
        let near = Near::start_with(span, RELAY, shelf, move |to, text| {
            let _ = say.send((to, text));
        });
        (near.unwrap(), said, log)
    }

    /// Both ends, with a test in place of the relay.
    struct Pair {
        taker: Near,
        giver: Near,
        said: [Said; 2],
        logs: [Arc<Log>; 2],
    }

    impl Pair {
        fn new(span: Duration) -> Self {
            let (taker, from_taker, takes) = near(false, span);
            let (giver, from_giver, gives) = near(true, span);
            taker.meet(&[GIVER], &[(GIVER, vec!["ver1".into(), "ver3".into()])]);
            giver.meet(&[TAKER], &[]);
            let said = [from_taker, from_giver];
            Self {
                taker,
                giver,
                said,
                logs: [takes, gives],
            }
        }

        fn pass_on(&self) {
            for (to, text) in self.said[0].try_iter() {
                assert_eq!(to, GIVER);
                self.giver.hear(TAKER, &text);
            }
            for (to, text) in self.said[1].try_iter() {
                assert_eq!(to, TAKER);
                self.taker.hear(GIVER, &text);
            }
        }

        fn open(span: Duration) -> Self {
            let pair = Self::new(span);
            pair.connect();
            pair
        }

        fn is_open(&self) -> bool {
            self.taker.way(GIVER).is_some_and(|way| way.is_open)
        }

        fn connect(&self) {
            poll_until("a way", || {
                self.pass_on();
                self.is_open().then_some(())
            });
        }

        fn ask(&self, request: Value) -> Option<Answer> {
            self.taker.taker().ask("ver3", &[], &request)
        }
    }

    fn read(mut answer: Answer) -> io::Result<Vec<u8>> {
        let mut all = Vec::new();
        answer.read_to_end(&mut all).map(|_| all)
    }

    #[test]
    fn files_come_one_answer_after_the_other() {
        let pair = Pair::open(SPAN);
        for length in [1, 16_380, 16_381, 2_500_000] {
            let answer = pair.ask(json!({"bytes": length})).unwrap();
            assert_eq!((answer.from, answer.length), (GIVER, length));
            assert!(read(answer).unwrap() == content(length), "{length}");
        }
        poll_until("the end of the last one", || {
            (pair.logs[1].gave.load(Ordering::Relaxed) == 2_532_762).then_some(())
        });
        let way = pair.taker.way(GIVER).unwrap();
        assert!(way.is_fresh() && way.calls.len() == 1 && way.calls[0].is_some());
        let ways = pair.taker.taker().ways();
        assert!(matches!(ways.as_slice(), [(line, _)] if *line == taking(GIVER)));
        // What is not there, and what nobody can be asked for.
        assert!(pair.ask(json!({"bytes": 0})).is_none());
        assert!(pair.ask(json!({"bytes": 1, "panic": true})).is_none());
        let taker = pair.taker.taker();
        let request = json!({"bytes": 1});
        assert!(taker.ask("ver2", &[], &request).is_none());
        assert!(taker.ask("ver3", &[GIVER], &request).is_none());
        assert!(taker.ask("ver1", &[TAKER], &request).is_some());
        // Nothing is needed any more.
        pair.taker.meet(&[GIVER], &[]);
        assert!(!pair.is_open() && pair.ask(request).is_none());
        let closed = |i: usize| pair.logs[i].closed.lock().unwrap().clone();
        assert_eq!(closed(0), [taking(GIVER)]);
        poll_until("the other side knows", || {
            (closed(1) == [giving(TAKER)]).then_some(())
        });
    }

    #[test]
    fn a_new_request_ends_the_one_before() {
        let pair = Pair::open(SPAN);
        let mut first = pair.ask(json!({"bytes": 12 << 20})).unwrap();
        first.read_exact(&mut [0; 100]).unwrap();
        drop(first);
        let second = pair.ask(json!({"bytes": 50_000})).unwrap();
        assert!(read(second).unwrap() == content(50_000));
        // While the first of these is being looked for, two more come. Nobody waits for the one in
        // the middle.
        let asked = || pair.logs[1].asked.load(Ordering::Relaxed);
        let before = asked();
        pair.taker.0.lines(|lines| {
            for (n, pause) in [(100, 300), (101, 0), (102, 0)] {
                let request = json!({"n": n, "bytes": 5, "pause": pause});
                lines.text(taking(GIVER), request.to_string());
            }
        });
        poll_until("both are done", || {
            let state = pair.giver.0.state();
            let giving = &state.givers[&TAKER];
            let is_idle = giving.job.is_none() && giving.next.is_none();
            (is_idle && asked() == before + 2).then_some(())
        });
    }

    #[test]
    fn whoever_has_nothing_is_not_called_back() {
        let (taker, said, _) = near(false, SPAN);
        let (giver, answers, _) = near(false, SPAN);
        taker.meet(&[GIVER], &[(GIVER, vec!["ver3".into()])]);
        let (to, text) = said.recv_timeout(SPAN).unwrap();
        assert!(to == GIVER && text.starts_with('t') && text.len() <= 900);
        giver.hear(TAKER, &text);
        giver.hear(TAKER, "");
        giver.hear(TAKER, "x0");
        giver.hear(TAKER, "g0");
        assert!(answers.recv_timeout(Duration::from_millis(300)).is_err());
        assert!(giver.0.state().givers.is_empty());
    }

    #[test]
    fn an_answer_that_breaks_off_is_an_error() {
        let pair = Pair::open(SPAN);
        let mut answer = pair.ask(json!({"bytes": 12 << 20})).unwrap();
        answer.read_exact(&mut [0; 100]).unwrap();
        pair.giver.meet(&[], &[]);
        assert!(read(answer).is_err());
        poll_until("it is known", || (!pair.is_open()).then_some(()));
        assert!(pair.ask(json!({"bytes": 1})).is_none());
        // Once the other one is back, there is a new way.
        pair.giver.meet(&[TAKER], &[]);
        pair.taker.again(GIVER);
        pair.connect();
        assert!(pair.ask(json!({"bytes": 1})).is_some());
    }

    #[test]
    fn whoever_is_slower_than_the_relay_is_left_alone() {
        let pair = Pair::open(Duration::from_millis(400));
        let began = Instant::now();
        assert!(pair.ask(json!({"bytes": 10, "pause": 3000})).is_none());
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(pair.taker.way(GIVER).is_none());
        let wanted = [(GIVER, vec!["ver3".into()])];
        pair.taker.meet(&[GIVER], &wanted);
        assert!(pair.taker.way(GIVER).is_none(), "it is not called again");
        pair.taker.again(GIVER);
        pair.taker.meet(&[GIVER], &wanted);
        assert!(pair.taker.way(GIVER).is_some(), "it was away in between");
    }

    /// The other end of a [`Near`], which can say anything.
    fn stranger(near: &Near, said: &Said, peer: u64, calls: bool) -> (Lines, Receiver<News>, Line) {
        let (tell, news) = channel();
        let lines = Lines::start(Kind::Files, RELAY, move |news| {
            let _ = tell.send(news);
        });
        let (lines, line) = (lines.unwrap(), Line { peer, calls });
        lines.open(line, 0);
        poll_until("a way", || {
            for (_, text) in said.try_iter() {
                lines.hear(line, text[1..].into());
            }
            news.try_iter().find_map(|news| match news {
                News::Say(_, text) => {
                    let who = if calls { 't' } else { 'g' };
                    near.hear(peer, &format!("{who}{text}"));
                    None
                }
                News::Open(_) => Some(()),
                _ => None,
            })
        });
        (lines, news, line)
    }

    #[test]
    fn nonsense_in_place_of_an_answer_is_an_error() {
        let (near, said, _) = near(false, SPAN);
        near.meet(&[GIVER], &[(GIVER, vec!["ver3".into()])]);
        let (lines, news, line) = stranger(&near, &said, GIVER, false);
        poll_until("open on this side, too", || {
            near.way(GIVER).filter(|way| way.is_open)
        });
        // Each is what comes after one request, and whether it begins like an answer. `N` is the
        // number of the request.
        let piece = |n: u32, length: usize| [&n.to_be_bytes()[..], &vec![1; length]].concat();
        for (head, pieces, begins) in [
            (r#"{"n":N,"length":16777217}"#, vec![], false),
            (r#"{"n":N,"length":5}"#, vec![6], true),
            (r#"{"n":N,"length":5}"#, vec![3, 3], true),
            (r#"{"n":N,"length":5}"#, vec![3, 0, 2], true),
        ] {
            let taker = near.taker();
            let asks = std::thread::spawn(move || {
                let answer = taker.ask("ver3", &[], &json!({"want": "blobs"}));
                (answer.is_some(), answer.map(read))
            });
            let n = poll_until("the request", || {
                news.try_iter().find_map(|news| match news {
                    News::Text(_, text) if text.contains("want") => {
                        let request: Value = serde_json::from_str(&text).unwrap();
                        request["n"].as_u64()
                    }
                    _ => None,
                })
            });
            let n = u32::try_from(n).unwrap();
            // None of these belongs to an answer.
            lines.datagram(line, piece(n, 5));
            for text in [
                "",
                "{",
                "[]",
                "7",
                r#"{"n":77,"length":3}"#,
                r#"{"length":3}"#,
            ] {
                lines.text(line, text.into());
            }
            for length in ["-1", "1.5", "\"5\"", "null", "1e30"] {
                lines.text(line, format!("{{\"n\":{n},\"length\":{length}}}"));
            }
            lines.text(line, head.replace('N', &n.to_string()));
            lines.text(line, head.replace('N', &n.to_string()));
            lines.datagram(line, piece(n + 1, 5));
            lines.datagram(line, vec![1, 2]);
            for length in &pieces {
                lines.datagram(line, piece(n, *length));
            }
            let (has_begun, answer) = asks.join().unwrap();
            assert_eq!(has_begun, begins, "{head}");
            let is_right = pieces.iter().sum::<usize>() == 5;
            assert_eq!(
                answer.is_some_and(|all| all.is_ok()),
                is_right,
                "{pieces:?}"
            );
        }
    }

    #[test]
    fn nonsense_in_place_of_a_request_has_no_answer() {
        let (near, said, log) = near(true, SPAN);
        let (lines, news, line) = stranger(&near, &said, TAKER, true);
        for text in [
            "{",
            "7",
            "[]",
            "null",
            r#"{"bytes":9}"#,
            r#"{"n":0,"bytes":9}"#,
            r#"{"n":-1,"bytes":9}"#,
            r#"{"n":4294967296,"bytes":9}"#,
            r#"{"n":"1","bytes":9}"#,
            r#"{"n":5,"stop":true}"#,
        ] {
            lines.text(line, text.into());
        }
        lines.datagram(line, vec![9; 3000]);
        lines.text(line, r#"{"n":4294967295,"bytes":3}"#.into());
        let mut heads = Vec::new();
        let content = poll_until("the only answer", || {
            news.try_iter().find_map(|news| match news {
                News::Text(_, text) => {
                    heads.push(text);
                    None
                }
                News::Bytes(_, bytes) => Some(bytes),
                _ => None,
            })
        });
        assert_eq!(heads, [r#"{"n":4294967295,"length":3}"#]);
        assert_eq!(content, [255, 255, 255, 255, 0, 1, 2]);
        assert_eq!(log.asked.load(Ordering::Relaxed), 1);
    }
}
