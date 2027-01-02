//! Ways straight to the others of an online room, past the relay, see `docs/online.md`. They are
//! faster and do not use up what the relay may pass on. Nothing depends on them.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use lf2_app::SeatWay;
use lf2_direct::{Given, Giver, Kind, Line, Lines, Near, News, Relay, Taker, Tally, Via, Way};
use lf2_stream::relay::{Answer, MOST_FILES};
use lf2_stream::{ShareSet, Want};
use serde_json::{json, Value};

use crate::lend::Lender;

/// What the relay tells the others, so that they know how to call this computer: by WebRTC.
pub const RTC: u64 = 1;

/// Keeps a mistake in those threads of `lf2_direct` from ending the program, which only loses the
/// direct ways then. The same goes for those that listen to gamepads, which start anew. Anywhere
/// else it ends at once, without a player seeing what comes of it.
pub fn outlive_mistakes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        let thread = std::thread::current();
        let goes_on = |name: &str| {
            name.starts_with(lf2_direct::THREAD) || crate::gamepads::outlives_mistake(name)
        };
        if !thread.name().is_some_and(goes_on) {
            std::process::abort();
        }
    }));
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Bytes of files that went over the direct ways, and over the relay.
type Both = [usize; 2];

fn add(both: &mut Both, is_direct: bool, bytes: usize) {
    both[usize::from(!is_direct)] += bytes;
}

/// How files came and went since the room was entered.
#[derive(Default)]
pub struct Traffic(Mutex<Totals>);

#[derive(Default)]
struct Totals {
    took: Both,
    gave: Both,
    /// How many of those taken and given were named in the log already.
    told_taken: usize,
    told_given: usize,
    /// How things were with each line last.
    ways: HashMap<Line, Way>,
}

fn milliseconds(time: Duration) -> u64 {
    time.as_millis() as u64
}

/// How things are with `ways`, for the log: how long each call took, and what is known of the last
/// way that was in use.
fn way_json<'a>(ways: impl Iterator<Item = &'a Way> + Clone) -> Value {
    let calls = ways.clone().flat_map(|way| &way.calls);
    let last = ways.max_by_key(|way| way.heard);
    json!({
        "open": calls.map(|took| took.map(milliseconds)).collect::<Vec<_>>(),
        "via": last.and_then(|way| way.via).map(Via::as_str),
        "trip": last.and_then(|way| way.trip).map(milliseconds),
    })
}

impl Traffic {
    pub fn took(&self, is_direct: bool, bytes: usize) {
        add(&mut lock(&self.0).took, is_direct, bytes);
    }

    pub fn gave(&self, is_direct: bool, bytes: usize) {
        add(&mut lock(&self.0).gave, is_direct, bytes);
    }

    /// Writes it into the log. Nothing in there says where anybody is.
    fn tell(&self, totals: &Totals, ways: Value) {
        let mut about = ways;
        about["for"] = "files".into();
        about["took"] = json!(totals.took);
        about["gave"] = json!(totals.gave);
        eprintln!("[lf2-desktop] ways {about}");
    }

    /// Everything has come that was to come, or nothing more will.
    fn has_taken(&self, ways: Vec<(Line, Way)>) {
        let mut totals = lock(&self.0);
        totals.ways.extend(ways);
        totals.told_taken = totals.took.iter().sum();
        let taken = totals.ways.iter().filter(|(line, _)| line.calls);
        self.tell(&totals, way_json(taken.map(|(_, way)| way)));
    }

    fn has_closed(&self, line: Line, way: &Way) {
        let mut totals = lock(&self.0);
        totals.ways.insert(line, way.clone());
        let given: usize = totals.gave.iter().sum();
        if !line.calls && given > totals.told_given {
            totals.told_given = given;
            self.tell(&totals, way_json([way].into_iter()));
        }
    }

    /// The room was left, maybe before everything had come.
    fn has_left(&self) {
        let totals = lock(&self.0);
        let is_told = totals.took.iter().sum::<usize>() == totals.told_taken;
        drop(totals);
        if !is_told {
            self.has_taken(Vec::new());
        }
    }
}

/// Where files can be had from without the relay. The ways come and go, and this stays.
#[derive(Clone, Default)]
pub struct Shortcut(Arc<Inside>);

#[derive(Default)]
struct Inside {
    taker: Mutex<Option<Taker>>,
    /// Gives files to the others.
    lender: Mutex<Option<Lender>>,
    traffic: Arc<Traffic>,
}

impl Shortcut {
    /// Asks somebody straight who has `of`, if there is a way to one who is not in `except`.
    pub fn want(&self, want: &Want, of: &ShareSet, except: &[u64]) -> Option<Answer> {
        let taker = lock(&self.0.taker).clone()?;
        let answer = taker.ask(&of.to_string(), except, &want.request(of))?;
        Some(Answer {
            from: answer.from,
            content: Box::new(answer),
        })
    }

    pub fn traffic(&self) -> &Arc<Traffic> {
        &self.0.traffic
    }

    /// Everything that was wanted is here.
    pub fn has_taken(&self) {
        let taker = lock(&self.0.taker).clone();
        let ways = taker.map(|taker| taker.ways()).unwrap_or_default();
        self.0.traffic.has_taken(ways);
    }
}

/// Answers the others. The relay has not looked at what they want.
struct Counter(Shortcut);

impl Giver for Counter {
    fn gives(&self) -> bool {
        let lender = lock(&self.0 .0.lender);
        let lends = lender.as_ref().and_then(Lender::lends);
        lends.is_some_and(|lends| !lends.is_empty())
    }

    fn answer(&self, request: &Value) -> Given {
        let lender = lock(&self.0 .0.lender).clone();
        let wanted = Want::read(request).filter(|(want, _)| match want {
            Want::Files(names) => {
                let different: HashSet<&String> = names.iter().collect();
                names.len() <= MOST_FILES && different.len() == names.len()
            }
            _ => true,
        });
        let answer = lender
            .zip(wanted)
            .map(|(lender, (want, set))| lender.answer(&want, &set));
        answer.unwrap_or_default()
    }

    fn gave(&self, files: usize) {
        self.0.traffic().gave(true, files);
    }

    fn closed(&self, line: Line, way: &Way) {
        self.0.traffic().has_closed(line, way);
    }
}

/// The relay passes on no longer datagrams than this, so there is nothing of use in longer ones.
const LONGEST_DATAGRAM: usize = 300;
/// So many datagrams wait for the game. That is more than half a minute of a full room.
const MOST_WAITING: usize = 4096;

/// How things are with somebody in a match, by the seat.
#[derive(Clone, Copy, Default)]
struct Relayed {
    got: Tally,
    sent: Tally,
}

/// The ways of one match. A datagram does not say which match it belongs to, so they end with it.
struct Duel {
    lines: Option<Lines>,
    /// The seat of this computer.
    slot: u64,
    /// The seats of all the others, and what came and went there by way of the relay.
    others: Vec<(u64, Relayed)>,
    arrived: Receiver<(u64, Vec<u8>)>,
    said: Receiver<(u64, String)>,
}

impl Duel {
    fn line(&self, seat: u64) -> Line {
        Line {
            peer: seat,
            calls: self.slot < seat,
        }
    }

    fn way(&self, seat: u64) -> Option<Way> {
        self.lines.as_ref()?.way(self.line(seat))
    }

    fn relayed(&mut self, seat: u64) -> Option<&mut Relayed> {
        let mut others = self.others.iter_mut();
        others
            .find(|(other, _)| *other == seat)
            .map(|(_, relayed)| relayed)
    }

    /// How the datagrams went to and from everybody, for the log.
    fn ways(&self) -> Value {
        let four =
            |got: Tally, sent: Tally| json!([got.messages, got.bytes, sent.messages, sent.bytes]);
        let seats = self.others.iter().map(|(seat, relayed)| {
            let way = self.way(*seat);
            let mut about = way_json(way.iter());
            let way = way.unwrap_or_default();
            about["seat"] = json!(seat);
            about["direct"] = four(way.got, way.sent);
            about["relay"] = four(relayed.got, relayed.sent);
            about
        });
        json!({"for": "match", "seats": seats.collect::<Vec<_>>()})
    }
}

/// Somebody in the room who has what is needed here, and which sets of it.
pub type Holder = (u64, Vec<String>);

/// The direct ways of a room.
pub struct Direct {
    /// The player does not mind that the others get to know the address of this computer.
    pub is_on: bool,
    relay: Option<Relay>,
    shortcut: Shortcut,
    near: Option<Near>,
    duel: Option<Duel>,
    /// Who was there the last time.
    met: (Vec<u64>, Vec<Holder>),
    say: Sender<(u64, String)>,
    said: Receiver<(u64, String)>,
}

impl Default for Direct {
    fn default() -> Self {
        let (say, said) = channel();
        Self {
            is_on: false,
            relay: None,
            shortcut: Shortcut::default(),
            near: None,
            duel: None,
            met: Default::default(),
            say,
            said,
        }
    }
}

impl Direct {
    pub fn shortcut(&self) -> &Shortcut {
        &self.shortcut
    }

    /// The relay is at `ip`, and says at the UDP port `stun` how this computer is seen from outside.
    pub fn set_relay(&mut self, ip: Option<IpAddr>, stun: Option<u16>) {
        self.relay = ip.map(|ip| Relay { ip, stun });
    }

    /// The others can have what `lender` has.
    pub fn give_from(&self, lender: Lender) {
        *lock(&self.shortcut.0.lender) = Some(lender);
    }

    /// Nobody plays. Files come straight from `holders`, and go straight to those of `present` who
    /// call. All of these can do that, and go by the `id` of the relay.
    pub fn meet(&mut self, present: Vec<u64>, holders: Vec<Holder>) {
        let Some(relay) = self.relay.filter(|_| self.is_on) else {
            return;
        };
        let met = (present, holders);
        if self.near.is_some() && self.met == met {
            return;
        }
        if self.near.is_none() {
            let (giver, say) = (Counter(self.shortcut.clone()), self.say.clone());
            let signal = move |to, text| {
                let _ = say.send((to, text));
            };
            match Near::start(relay, giver, signal) {
                Ok(near) => {
                    *lock(&self.shortcut.0.taker) = Some(near.taker());
                    self.near = Some(near);
                }
                Err(err) => {
                    eprintln!("[lf2-desktop] no direct ways: {err}");
                    self.is_on = false; // It will not be different the next time.
                    return;
                }
            }
        }
        if let Some(near) = &self.near {
            near.meet(&met.0, &met.1);
        }
        self.met = met;
    }

    /// The line is for a match from now on, or there is no room any more.
    pub fn part(&mut self) {
        if self.near.take().is_some() {
            *lock(&self.shortcut.0.taker) = None;
        }
    }

    /// There is no room any more. Writes into the log what came of files that are not all here.
    pub fn leave(&mut self) {
        self.part();
        self.shortcut.traffic().has_left();
    }

    /// Somebody said this by way of the relay.
    pub fn hear(&self, from: u64, text: &str) {
        if let Some(near) = &self.near {
            near.hear(from, text);
        }
    }

    /// Somebody is back in the room.
    pub fn again(&self, id: u64) {
        if let Some(near) = &self.near {
            near.again(id);
        }
    }

    /// A match with rollback begins, in which this computer has seat `slot`. Others can have it with
    /// this one, and those of `seats` can be reached without the relay. None of them has to be.
    pub fn begin(&mut self, slot: u64, others: impl Iterator<Item = u64>, seats: &[u64]) {
        self.part();
        let (say, said) = channel();
        // Nobody waits in the thread of the lines. What does not fit is lost, like so much else.
        let (arrive, arrived) = sync_channel(MOST_WAITING);
        let news = move |news| match news {
            News::Say(line, text) => {
                let _ = say.send((line.peer, text));
            }
            News::Bytes(line, bytes) if bytes.len() <= LONGEST_DATAGRAM => {
                let _ = arrive.try_send((line.peer, bytes));
            }
            _ => {}
        };
        let relay = self.relay.filter(|_| self.is_on && !seats.is_empty());
        let lines = relay.and_then(|relay| match Lines::start(Kind::Datagrams, relay, news) {
            Ok(lines) => Some(lines),
            Err(err) => {
                eprintln!("[lf2-desktop] no direct ways: {err}");
                None
            }
        });
        let duel = Duel {
            lines,
            slot,
            others: others.map(|seat| (seat, Relayed::default())).collect(),
            arrived,
            said,
        };
        if let Some(lines) = &duel.lines {
            for seat in seats {
                lines.open(duel.line(*seat), 0);
            }
        }
        self.duel = Some(duel);
    }

    /// Closes the direct ways of the match. What was to be sent until now is on its way then, and
    /// [`Self::ways`] has all of it. Before that the thread of the lines may be a little behind.
    pub fn finish(&mut self) {
        if let Some(lines) = self.duel.as_mut().and_then(|duel| duel.lines.as_mut()) {
            lines.finish();
        }
    }

    /// The match is over. Writes into the log how the datagrams went.
    pub fn end(&mut self) {
        self.finish();
        if let Some(ways) = self.ways() {
            eprintln!("[lf2-desktop] ways {ways}");
        }
        self.duel = None;
    }

    /// How the datagrams of the running match went to and from everybody.
    pub fn ways(&self) -> Option<Value> {
        self.duel.as_ref().map(Duel::ways)
    }

    /// Sends a datagram of the match, if there is a way.
    pub fn send(&self, seat: u64, datagram: &[u8]) {
        if let Some((duel, lines)) = self.playing() {
            lines.datagram(duel.line(seat), datagram.to_vec());
        }
    }

    /// The datagrams that came straight from the others, with the seat of each.
    pub fn arrived(&self) -> Vec<(u64, Vec<u8>)> {
        let duel = self.duel.iter();
        duel.flat_map(|duel| duel.arrived.try_iter()).collect()
    }

    /// A datagram of `bytes` bytes came from `seat` by way of the relay.
    pub fn came_by_relay(&mut self, seat: u64, bytes: usize) {
        if let Some(relayed) = self.duel.as_mut().and_then(|duel| duel.relayed(seat)) {
            relayed.got.add(bytes);
        }
    }

    /// The relay was given a datagram of `bytes` bytes for `seat`.
    pub fn went_by_relay(&mut self, seat: u64, bytes: usize) {
        if let Some(relayed) = self.duel.as_mut().and_then(|duel| duel.relayed(seat)) {
            relayed.sent.add(bytes);
        }
    }

    fn playing(&self) -> Option<(&Duel, &Lines)> {
        let duel = self.duel.as_ref()?;
        Some((duel, duel.lines.as_ref()?))
    }

    /// Somebody in the match said this by way of the relay.
    pub fn hear_in_match(&self, seat: u64, text: &str) {
        if let Some((duel, lines)) = self.playing() {
            lines.hear(duel.line(seat), text.to_owned());
        }
    }

    /// Somebody is back in the match, or this computer is.
    pub fn again_in_match(&self, seat: u64) {
        if let Some((duel, lines)) = self.playing() {
            lines.again(duel.line(seat));
        }
    }

    /// What is to be said to which seat in the match by way of the relay.
    pub fn said_in_match(&self) -> Vec<(u64, String)> {
        let duel = self.duel.iter();
        duel.flat_map(|duel| duel.said.try_iter()).collect()
    }

    /// The way from `seat` in the running match. There is none to say for this computer, or if
    /// nothing but the relay can be used in the match.
    pub fn way_in_match(&self, seat: u64) -> Option<SeatWay> {
        let duel = self.duel.as_ref()?;
        duel.others.iter().find(|(other, _)| *other == seat)?;
        let is_fresh = duel.way(seat).is_some_and(|way| way.is_fresh());
        Some(if is_fresh {
            SeatWay::Direct
        } else {
            SeatWay::Relay
        })
    }

    #[cfg(test)]
    pub fn is_open_in_match(&self, seat: u64) -> bool {
        let way = self.duel.as_ref().and_then(|duel| duel.way(seat));
        way.is_some_and(|way| way.is_open)
    }

    /// Whether files can go straight to or from somebody in the room.
    pub fn is_open(&self, id: u64) -> bool {
        self.near.as_ref().is_some_and(|near| near.is_open(id))
    }

    /// What is to be said to whom by way of the relay.
    pub fn said(&self) -> Vec<(u64, String)> {
        self.said.try_iter().collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::net::{Ipv4Addr, TcpListener};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use lf2_core::constants::Edition;
    use lf2_stream::{sha256_hex, FileRelay};
    use lf2_testkit::wait::poll_until;

    use super::*;
    use crate::borrow::{Borrowing, Order};
    use crate::file_relay_double::{give, serve};
    use crate::library::tests::write_packed;
    use crate::library::Library;

    const TAKER: u64 = 4;
    const GIVER: u64 = 7;

    /// The direct ways of somebody who gives the files of `library`, which the relay at `address`
    /// passes on as well.
    pub(crate) fn giver(library: &Library, address: &str) -> Direct {
        let mut direct = Direct {
            is_on: true,
            ..Direct::default()
        };
        direct.set_relay(Some(Ipv4Addr::LOCALHOST.into()), None);
        let traffic = direct.shortcut().traffic().clone();
        let lender = Lender::new(library.clone(), FileRelay::new(address), traffic);
        poll_until("what it has", || lender.lends().map(|_| ()));
        direct.give_from(lender);
        direct
    }

    /// Two computers, and a relay that passes files on, too.
    struct Two {
        root: PathBuf,
        taker: Direct,
        giver: Direct,
        player: Library,
        relay: FileRelay,
        /// How often the relay was asked.
        asked: Arc<AtomicUsize>,
    }

    impl Two {
        fn new(name: &str) -> Self {
            let root = format!("lf2_direct_{name}_{}", std::process::id());
            let root = std::env::temp_dir().join(root);
            let _ = fs::remove_dir_all(&root);
            write_packed(&root.join("theirs"), &["ver3"], 1);
            let theirs = Library::new(root.join("theirs"), Edition::Vanilla, None);
            let borrowed = Some(root.join("borrowed"));
            let player = Library::new(root.join("own"), Edition::Vanilla, borrowed);
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let asked = Arc::new(AtomicUsize::new(0));
            serve(listener, {
                let (theirs, asked) = (theirs.clone(), Arc::clone(&asked));
                move |request| {
                    asked.fetch_add(1, Ordering::Relaxed);
                    give(&theirs, GIVER, &request)
                }
            });
            let mut two = Self {
                root,
                taker: giver(&player, &address),
                giver: giver(&theirs, &address),
                player,
                relay: FileRelay::new(&address),
                asked,
            };
            two.giver.meet(vec![TAKER], Vec::new());
            let holders = vec![(GIVER, vec!["ver3".to_owned()])];
            two.taker.meet(vec![GIVER], holders);
            poll_until("a way", || {
                for (to, text) in two.taker.said() {
                    assert_eq!(to, GIVER);
                    two.giver.hear(TAKER, &text);
                }
                for (to, text) in two.giver.said() {
                    assert_eq!(to, TAKER);
                    two.taker.hear(GIVER, &text);
                }
                two.taker.is_open(GIVER).then_some(())
            });
            two
        }

        /// Gets everything, and returns how many bytes of files that is.
        fn get(&self) -> usize {
            let ver3: ShareSet = "ver3".parse().unwrap();
            let borrowing = Borrowing::start(Order {
                relay: self.relay.clone(),
                shortcut: self.taker.shortcut().clone(),
                pass: "seat".into(),
                sets: vec![ver3.clone()],
                except: Vec::new(),
                library: self.player.clone(),
                store: self.player.borrowed().unwrap().clone(),
                pause: Duration::from_millis(1),
            });
            let end = poll_until("the files", || borrowing.progress().end);
            assert_eq!(end, Ok(()));
            let (found, _) = self.player.open(&ver3).unwrap();
            let files = found.manifest.files().iter();
            let files: HashMap<_, _> = files.map(|file| (&file.sha256, file.packed)).collect();
            files.values().sum()
        }
    }

    impl Drop for Two {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn totals(direct: &Direct) -> (Both, Both) {
        let totals = lock(&direct.shortcut().traffic().0);
        (totals.took, totals.gave)
    }

    #[test]
    fn files_come_straight_from_the_others() {
        let mut two = Two::new("straight");
        let all = two.get();
        assert_eq!(two.asked.load(Ordering::Relaxed), 0);
        assert_eq!(totals(&two.taker), ([all, 0], [0, 0]));
        poll_until("the end of the last answer", || {
            (totals(&two.giver) == ([0, 0], [all, 0])).then_some(())
        });
        // Nobody can tell from it where somebody is.
        let ways = lock(&two.taker.shortcut().traffic().0).ways.clone();
        let about = way_json(ways.values());
        let open = about["open"].as_array().unwrap();
        assert!(open.len() == 1 && open[0].is_u64(), "{about}");
        assert_eq!(about.as_object().unwrap().len(), 3);

        two.taker.part();
        let gone = || {
            let totals = lock(&two.giver.shortcut().traffic().0);
            (totals.told_given == all).then_some(())
        };
        poll_until("a line in the log of the giver", gone);
    }

    #[test]
    fn what_came_is_in_the_log_even_if_it_is_not_all() {
        let mut two = Two::new("unfinished");
        let told = |two: &Two| {
            let totals = lock(&two.taker.shortcut().traffic().0);
            (totals.told_taken, totals.ways.len())
        };
        two.taker.shortcut().traffic().took(true, 5);
        two.taker.shortcut().traffic().took(false, 2);
        assert_eq!(told(&two), (0, 0));
        two.taker.leave();
        assert_eq!(told(&two), (7, 1), "with the way that they came");
        let all = Two::new("finished");
        let size = all.get();
        assert_eq!(told(&all), (size, 1));
    }

    #[test]
    fn the_relay_helps_out_once_the_way_is_gone() {
        let mut two = Two::new("gone");
        two.giver.part();
        // The taker has not heard of it yet, or it has.
        let all = two.get();
        assert!(two.asked.load(Ordering::Relaxed) > 0);
        assert_eq!(totals(&two.taker), ([0, all], [0, 0]));
        assert_eq!(totals(&two.giver), ([0, 0], [0, 0]));
    }

    #[test]
    fn nobody_gets_what_was_not_offered() {
        let two = Two::new("offered");
        let counter = Counter(two.giver.shortcut().clone());
        assert!(counter.gives());
        let manifest = json!({"want": "manifest", "of": "ver3"});
        assert!(!counter.answer(&manifest).content.is_empty());
        let guest = "guest:ver3".parse().unwrap();
        let (found, _) = two.giver_library().open(&guest).unwrap();
        let files = found.manifest.files();
        let (one, other) = (&files[0], &files[1]);
        let given = counter.answer(&json!({
            "n": 1, "want": "blobs", "of": "guest:ver3", "more": [],
            "sha": [one.sha256, "ab", other.sha256],
        }));
        let size = one.packed + other.packed;
        assert_eq!((given.files, given.content.len()), (size, size + 2 * 36));
        for nonsense in [
            json!(null),
            json!([]),
            json!({}),
            json!({"want": "manifest"}),
            json!({"want": "manifest", "of": 3}),
            json!({"want": "manifest", "of": "ver1"}),
            json!({"want": "manifest", "of": "../ver3"}),
            json!({"want": "everything", "of": "ver3"}),
            json!({"want": "blobs", "of": "ver3"}),
            json!({"want": "blobs", "of": "ver3", "sha": {}}),
            json!({"want": "blobs", "of": "ver3", "sha": [one.sha256, 4]}),
            json!({"want": "blobs", "of": "ver3", "sha": [one.sha256, one.sha256]}),
            json!({"want": "blobs", "of": "ver3", "sha": vec![&one.sha256; 300]}),
            json!({"want": "blobs", "of": "ver3", "sha": ["ab"]}),
        ] {
            assert_eq!(counter.answer(&nonsense), Given::default(), "{nonsense}");
        }
        assert!(!Counter(Shortcut::default()).gives());
    }

    impl Two {
        fn giver_library(&self) -> Library {
            Library::new(self.root.join("theirs"), Edition::Vanilla, None)
        }
    }

    /// An edition in which there are pictures of these sizes.
    fn write_pictures(dir: &Path, sizes: &[usize]) -> Vec<String> {
        for folder in ["cas", "manifests"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let (mut files, mut names) = (serde_json::Map::new(), Vec::new());
        for (n, size) in sizes.iter().enumerate() {
            let bytes = vec![n as u8; *size];
            let sha256 = sha256_hex(&bytes);
            let url = format!("cas/{n}.bmp");
            fs::write(dir.join(&url), bytes).unwrap();
            let info = json!({"url": url, "size": size, "compressedSize": size, "sha256": sha256});
            files.insert(format!("sprite/{n}.bmp"), info);
            names.push(sha256);
        }
        let manifest = json!({"edition": "ver1", "family": "kate", "files": files});
        fs::write(dir.join("manifests/ver1.json"), manifest.to_string()).unwrap();
        names
    }

    #[test]
    fn an_answer_has_as_much_as_a_page_counts_on() {
        use crate::lend::{Shelf, Through};
        let root = format!("lf2_direct_limit_{}", std::process::id());
        let root = std::env::temp_dir().join(root);
        // The third one fits exactly, without what stands in front of each file.
        let sizes = [(1 << 20) + 1, 1_000_000, (1 << 20) - 1_000_000, 1];
        let names = write_pictures(&root, &sizes);
        let library = Library::new(root.clone(), Edition::Kate1, None);
        let shelf = Shelf::open(&library, &"ver1".parse().unwrap()).unwrap();
        let given = |which: &[usize]| {
            let names = which.iter().map(|n| names[*n].clone()).collect();
            shelf.answer(&Want::Files(names), Through::DirectWay).files
        };
        assert_eq!(given(&[0, 3]), sizes[0], "a longer one goes alone");
        assert_eq!(given(&[1, 2]), 1 << 20);
        assert_eq!(given(&[1, 2, 3]), 1 << 20);
        assert_eq!(given(&[1, 0, 3]), 1_000_000, "nothing behind one too many");
        fs::remove_dir_all(&root).unwrap();
    }
}
