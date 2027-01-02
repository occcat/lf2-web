//! Two ends in one process, with a test in place of the relay.

use std::net::Ipv4Addr;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use lf2_direct::{Kind, Line, Lines, News, Relay, Via};

const PATIENCE: Duration = Duration::from_secs(20);

struct End {
    line: Line,
    lines: Lines,
    news: Receiver<News>,
    /// Everything but what the other side has to hear.
    seen: Vec<News>,
}

/// Breaks the thread of the lines that hear it.
const FATAL: &str = "fatal";

impl End {
    fn new(kind: Kind, calls: bool) -> Self {
        let (tell, news) = channel();
        let relay = Relay {
            ip: Ipv4Addr::LOCALHOST.into(),
            stun: None,
        };
        let lines = Lines::start(kind, relay, move |news| {
            assert!(!matches!(&news, News::Text(_, text) if text == FATAL));
            let _ = tell.send(news);
        });
        let line = Line { peer: 5, calls };
        let lines = lines.unwrap();
        lines.open(line, 0);
        Self {
            line,
            lines,
            news,
            seen: Vec::new(),
        }
    }

    /// Passes on what this end says, as long as `passes` lets it.
    fn speak(&mut self, other: &Lines, line: Line, passes: &mut impl FnMut(&str) -> bool) {
        for news in self.news.try_iter() {
            match news {
                News::Say(_, text) if passes(&text) => other.hear(line, text),
                News::Say(..) => {}
                news => self.seen.push(news),
            }
        }
    }

    fn has(&self, news: &News) -> bool {
        self.seen.contains(news)
    }
}

struct Pair {
    caller: End,
    other: End,
}

impl Pair {
    fn new(kind: Kind) -> Self {
        let [caller, other] = [true, false].map(|calls| End::new(kind, calls));
        Self { caller, other }
    }

    #[track_caller]
    fn run_until(&mut self, what: &str, passes: bool, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + PATIENCE;
        while !done(self) {
            assert!(Instant::now() < end, "{what}: {:?}", self.seen());
            let (a, b) = (&mut self.caller, &mut self.other);
            a.speak(&b.lines, b.line, &mut |_| passes);
            b.speak(&a.lines, a.line, &mut |_| passes);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The lengths only, since there can be a lot.
    fn seen(&self) -> [Vec<String>; 2] {
        [&self.caller, &self.other].map(|end| {
            let short = |news: &News| match news {
                News::Bytes(_, bytes) => format!("{} bytes", bytes.len()),
                news => format!("{news:?}"),
            };
            end.seen.iter().map(short).collect()
        })
    }

    fn open(&mut self) {
        self.run_until("open", true, |pair| {
            [&pair.caller, &pair.other].map(|end| end.has(&News::Open(end.line))) == [true; 2]
        });
    }
}

#[test]
fn datagrams_go_both_ways() {
    let mut pair = Pair::new(Kind::Datagrams);
    pair.open();
    for n in 0..30u8 {
        let (caller, other) = (&pair.caller, &pair.other);
        caller.lines.datagram(caller.line, vec![n; 185]);
        other.lines.datagram(other.line, vec![n; 300]);
        std::thread::sleep(Duration::from_millis(5));
    }
    let count = |end: &End, length: usize| {
        let is_one = |news: &&News| matches!(news, News::Bytes(_, bytes) if bytes.len() == length);
        end.seen.iter().filter(is_one).count()
    };
    // Some may get lost, but hardly any on the same computer.
    pair.run_until("datagrams", true, |pair| {
        count(&pair.other, 185) > 20 && count(&pair.caller, 300) > 20
    });
    pair.run_until("where the other one is", true, |pair| {
        [&pair.caller, &pair.other].iter().all(|end| {
            let way = end.lines.way(end.line).unwrap();
            way.via == Some(Via::Host) && way.trip.is_some()
        })
    });
}

#[test]
fn the_end_comes_after_everything_that_was_to_be_sent() {
    let mut pair = Pair::new(Kind::Datagrams);
    pair.open();
    let caller = &mut pair.caller;
    for n in 0..30u8 {
        caller.lines.datagram(caller.line, vec![n; 48]);
    }
    caller.lines.finish();
    let sent = caller.lines.way(caller.line).unwrap().sent;
    assert_eq!((sent.messages, sent.bytes), (30, 30 * 48));
    // It can still be asked for more, in vain.
    caller.lines.datagram(caller.line, vec![1]);
    caller.lines.finish();
    assert_eq!(caller.lines.way(caller.line).unwrap().sent, sent);
}

#[test]
fn an_answer_arrives_in_order_behind_its_length() {
    let mut pair = Pair::new(Kind::Files);
    pair.open();
    let (asks, gives) = (pair.caller.line, pair.other.line);
    let question = r#"{"n":3000000000,"sha":["x"]}"#.to_owned();
    pair.caller.lines.text(asks, question.clone());
    pair.run_until("the question", true, |pair| {
        pair.other.has(&News::Text(gives, question.clone()))
    });
    let content: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    pair.other
        .lines
        .answer(gives, 3_000_000_000, content.clone());
    pair.run_until("the end", true, |pair| {
        pair.other.has(&News::Answered(gives))
    });
    let length = |end: &End| -> usize {
        let pieces = end.seen.iter().filter_map(|news| match news {
            News::Bytes(_, bytes) => Some(bytes.len() - 4),
            _ => None,
        });
        pieces.sum()
    };
    pair.run_until("the answer", true, |pair| {
        length(&pair.caller) == content.len()
    });
    let head = r#"{"n":3000000000,"length":3000000}"#;
    let mut got = Vec::new();
    for news in &pair.caller.seen[1..] {
        match news {
            News::Text(_, text) => assert!(text == head && got.is_empty(), "{text}"),
            News::Bytes(_, bytes) => {
                assert!(bytes.len() <= 16 << 10);
                assert_eq!(bytes[..4], 3_000_000_000u32.to_be_bytes());
                got.extend_from_slice(&bytes[4..]);
            }
            news => panic!("{news:?}"),
        }
    }
    assert!(got == content);
}

#[test]
fn an_answer_that_nobody_wants_ends() {
    let mut pair = Pair::new(Kind::Files);
    pair.open();
    let gives = pair.other.line;
    pair.other.lines.answer(gives, 1, vec![1; 12 << 20]);
    pair.other.lines.stop(gives);
    pair.other.lines.answer(gives, 2, vec![2; 20_000]);
    let last = |pair: &Pair| {
        let all = pair.caller.seen.iter();
        let pieces = all.filter_map(|news| match news {
            News::Bytes(_, bytes) => Some((bytes[3], bytes.len() - 4)),
            _ => None,
        });
        let (one, two): (Vec<_>, Vec<_>) = pieces.partition(|(n, _)| *n == 1);
        let sum = |pieces: Vec<(u8, usize)>| pieces.iter().map(|(_, length)| length).sum::<usize>();
        (sum(one), sum(two))
    };
    pair.run_until("the second answer", true, |pair| last(pair).1 == 20_000);
    assert!(last(&pair).0 < 2 << 20, "the rest of the first is not sent");
}

#[test]
fn whoever_hangs_up_tells_the_other_side() {
    for closes in [true, false] {
        let mut pair = Pair::new(Kind::Datagrams);
        pair.open();
        let (end, other) = match closes {
            true => (&pair.caller, pair.other.line),
            false => (&pair.other, pair.caller.line),
        };
        let begin = Instant::now();
        end.lines.close(end.line);
        pair.run_until("closed", true, |pair| {
            let end = if closes { &pair.other } else { &pair.caller };
            end.has(&News::Closed(other))
        });
        // Otherwise it would only notice that nothing comes any more.
        assert!(begin.elapsed() < Duration::from_secs(2));
    }
}

#[test]
fn a_call_that_was_lost_is_repeated() {
    let mut pair = Pair::new(Kind::Datagrams);
    let begin = Instant::now();
    pair.run_until("lost", false, |_| {
        begin.elapsed() > Duration::from_millis(300)
    });
    assert!(pair.caller.seen.is_empty() && pair.other.seen.is_empty());
    pair.caller.lines.again(pair.caller.line);
    pair.open();
}

#[test]
fn nonsense_from_the_other_side_does_no_harm() {
    // What a page would say, and that with one thing wrong in it.
    let mut pair = Pair::new(Kind::Files);
    let mut said = Vec::new();
    let end = Instant::now() + PATIENCE;
    while said.is_empty()
        || !said
            .last()
            .is_some_and(|text: &String| text.starts_with('0'))
    {
        assert!(Instant::now() < end);
        said.extend(pair.caller.news.try_iter().filter_map(|news| match news {
            News::Say(_, text) => Some(text),
            _ => None,
        }));
    }
    let line = pair.other.line;
    for round in 0..40 {
        for text in &said {
            let mut letters = text.clone().into_bytes();
            let at = 1 + (round * 7919) % (letters.len() - 1);
            letters[at] = b"AZz09-_*"[round % 8];
            letters.truncate(if round % 5 == 4 { at } else { letters.len() });
            let text = String::from_utf8(letters).unwrap();
            pair.other.lines.hear(line, text);
        }
    }
    for text in ["", "0", "9", "x", "0eyJ0dXJuIjoxfQ", "\u{961f}"] {
        pair.other.lines.hear(line, text.into());
        pair.caller.lines.hear(pair.caller.line, text.into());
    }
    std::thread::sleep(Duration::from_millis(300)); // Another call right after one is ignored.
    pair.caller.lines.again(pair.caller.line);
    pair.caller.seen.clear();
    pair.other.seen.clear();
    pair.open();
}

#[test]
fn a_mistake_in_the_thread_only_costs_the_ways() {
    let mut pair = Pair::new(Kind::Files);
    pair.open();
    let [caller, other] = [&pair.caller, &pair.other].map(|end| end.line);
    let way = pair.caller.lines.way(caller).unwrap();
    assert!(way.is_open && way.calls.len() == 1 && way.calls[0].is_some());
    pair.caller.lines.text(caller, FATAL.into());
    pair.run_until("the end", true, |pair| pair.other.has(&News::Closed(other)));
    assert_eq!(pair.other.lines.way(other), None);
    // It can still be asked for anything, in vain.
    pair.other.lines.open(other, 9);
    pair.other.lines.datagram(other, vec![1]);
    assert!(!pair.other.lines.way(other).unwrap().is_open);
}
