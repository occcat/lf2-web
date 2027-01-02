//! Gets the files that an online room needs from the others in it, in a thread of its own.
//!
//! The manifest says what belongs to a set of files. What is here already does not come again, be it
//! from an earlier room, from another edition, or from a connection that broke. The game data come
//! first. They are enough to play, so they are handed over at once. Pictures and sounds follow in the
//! order that the game asks for, and the music of an edition is last.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use lf2_stream::relay::{Answer, MOST_BYTES, MOST_FILES};
use lf2_stream::{
    Borrowed, BorrowedStore, FileRelay, GuestList, Refusal, ShareSet, SharedFile, SharedManifest,
    StreamError, Want,
};

use crate::direct::Shortcut;
use crate::library::{is_game_data, Library, Parts};

/// What one request asks for to begin with, and at most. A longer file is asked for alone.
const FIRST_BATCH: usize = 256 << 10;
const MOST_BATCH: usize = 1 << 20;
/// The same while a match is running, whose own messages take the same way.
const MOST_BATCH_IN_MATCH: usize = 256 << 10;
/// How long one request should take. What matters more must not wait behind it for long.
const BATCH_TIME: f64 = 2.0;
/// How often in a row nothing may come before this gives up.
const PATIENCE: u32 = 6;
/// Once the game data are here it only takes a rest, this many times as long as after one failure.
/// The player is in the room by then, and somebody may come who has the files.
const REST: u32 = 8;
/// How many players can be left out of a request.
const MOST_EXCEPT: usize = 16;

/// How far it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// Bytes that have come, and that have to come altogether: of the game data, and once these are
    /// here of the other files. Nobody knows at first.
    pub have: usize,
    pub all: usize,
    /// Bytes in a second, once some have come.
    pub speed: Option<f64>,
    /// Why nothing comes at the moment, for the player.
    pub trouble: String,
    /// What the sets consist of, once the game data of all of them are here. There may be others
    /// later, if somebody gave a wrong manifest.
    pub parts: Option<Parts>,
    /// It is over, with a reason for the player if it did not work out.
    pub end: Option<Result<(), String>>,
}

impl Progress {
    /// How many seconds it will take, if it goes on like this.
    pub fn seconds_left(&self) -> Option<f64> {
        let left = self.all.saturating_sub(self.have) as f64;
        self.speed.map(|speed| left / speed.max(1.0))
    }
}

/// What is to be fetched, and from where.
pub struct Order {
    pub relay: FileRelay,
    /// Goes before the relay where there is one.
    pub shortcut: Shortcut,
    /// Stands for the seat in the room.
    pub pass: String,
    pub sets: Vec<ShareSet>,
    /// Players who do not have what the room plays, by their `id`.
    pub except: Vec<u64>,
    /// Where they are to stay, and the files that are here already.
    pub library: Library,
    pub store: BorrowedStore,
    /// How long to wait after something did not work out, if the relay does not say.
    pub pause: Duration,
}

/// What the thread and the game have to tell each other.
#[derive(Default)]
struct Desk {
    progress: Progress,
    /// Files that have come since the game data were handed over, by their SHA-256.
    arrived: Vec<(String, Vec<u8>)>,
    /// What the game wants to have first, by SHA-256 and with its place in that order.
    first: HashMap<String, usize>,
    in_match: bool,
}

/// Files on their way. Dropping it calls it off. What has come so far stays for the next time.
pub struct Borrowing {
    desk: Arc<Mutex<Desk>>,
    called_off: Arc<AtomicBool>,
}

impl Borrowing {
    pub fn start(order: Order) -> Self {
        let desk = Arc::new(Mutex::new(Desk::default()));
        let called_off = Arc::new(AtomicBool::new(false));
        let mut worker = Worker {
            desk: Arc::clone(&desk),
            called_off: Arc::clone(&called_off),
            batch: FIRST_BATCH,
            failures: 0,
            detour: false,
            is_playable: false,
            own: HashMap::new(),
            order,
        };
        let spawned = std::thread::Builder::new()
            .name("lf2-borrow".into())
            .spawn(move || {
                let end = worker.run();
                worker.report(|progress| progress.end = Some(end));
            });
        if let Err(err) = spawned {
            lock(&desk).progress.end = Some(Err(format!("No thread: {err}")));
        }
        Self { desk, called_off }
    }

    pub fn progress(&self) -> Progress {
        lock(&self.desk).progress.clone()
    }

    /// The files that have come since the last call, by their SHA-256. Those from before
    /// [`Progress::parts`] was there are only on the disk.
    pub fn take_arrived(&self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut lock(&self.desk).arrived)
    }

    /// Asks for the files with these SHA-256 before all others, in this order.
    pub fn want_first(&self, files: impl IntoIterator<Item = String>) {
        let mut first = HashMap::new();
        for (place, sha256) in files.into_iter().enumerate() {
            first.entry(sha256).or_insert(place);
        }
        lock(&self.desk).first = first;
    }

    /// Takes smaller steps while a match is running.
    pub fn set_in_match(&self, in_match: bool) {
        lock(&self.desk).in_match = in_match;
    }
}

impl Drop for Borrowing {
    fn drop(&mut self) {
        self.called_off.store(true, Ordering::Relaxed);
    }
}

fn lock(desk: &Mutex<Desk>) -> std::sync::MutexGuard<'_, Desk> {
    desk.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A set whose manifest is here.
struct Part {
    set: ShareSet,
    content: Borrowed,
    /// Who gave the manifest.
    from: u64,
}

/// In which order files are of use unless the game says more about it: the game data, what can be
/// seen and heard, and then the music that is among the sounds of some editions.
fn rank(path: &str) -> u8 {
    // `data/m_6.wav`, but not `data/m_ok.wav`, which is the sound of a button.
    let is_music = || {
        let number = ["m_", "mn", "mg"].into_iter().find_map(|start| {
            let name = path.strip_prefix("data/")?;
            name.strip_prefix(start)
        });
        number.is_some_and(|number| number.starts_with(|c: char| c.is_ascii_digit()))
    };
    if is_game_data(path) {
        0
    } else {
        1 + u8::from(is_music())
    }
}

/// How many of `files` go into the next request.
fn batch_of(files: &[SharedFile], most: usize) -> usize {
    let mut bytes = 0;
    let fits = files.iter().take(MOST_FILES).take_while(|file| {
        bytes += file.packed;
        bytes <= most
    });
    fits.count().max(1).min(files.len())
}

struct Worker {
    order: Order,
    desk: Arc<Mutex<Desk>>,
    called_off: Arc<AtomicBool>,
    /// How many bytes the next request asks for.
    batch: usize,
    /// How often nothing came since something did.
    failures: u32,
    /// An answer broke off on the direct way. The next one comes through the relay.
    detour: bool,
    /// The game data have been handed over.
    is_playable: bool,
    /// The player's own files by their SHA-256, and where they are.
    own: HashMap<String, (SharedFile, BorrowedStore)>,
}

impl Worker {
    fn report(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut lock(&self.desk).progress);
    }

    fn run(&mut self) -> Result<(), String> {
        self.own = self.order.library.own_files();
        loop {
            match self.get_all() {
                Err(trouble) if self.is_playable && !self.called_off.load(Ordering::Relaxed) => {
                    self.failures = 0;
                    self.report(|progress| progress.trouble = trouble);
                    self.rest(self.order.pause * REST)?;
                }
                end => return end,
            }
        }
    }

    fn get_all(&mut self) -> Result<(), String> {
        let begin = Instant::now();
        loop {
            let mut parts = Vec::new();
            for set in self.order.sets.clone() {
                parts.push(self.describe(set)?);
            }
            // The files of one set are also those of another: each comes once.
            let files = self.missing(&parts);
            let (data, others): (Vec<_>, Vec<_>) =
                (files.into_iter()).partition(|file| is_game_data(&file.path));
            let size = |files: &[SharedFile]| files.iter().map(|file| file.packed).sum::<usize>();
            let (first, then) = (size(&data), size(&others));
            self.report(|progress| (progress.have, progress.all) = (0, first));
            // If somebody gave a manifest that makes no sense, it has to come from somebody else.
            if !self.fetch(data, &parts)? {
                continue;
            }
            let found = parts.iter();
            let found = found.map(|part| (part.set.clone(), part.content.clone()));
            let found: Parts = Arc::new(found.collect());
            self.report(|progress| {
                (progress.have, progress.all) = (0, then);
                progress.parts = Some(found);
            });
            if !self.is_playable {
                let megabytes = then as f64 / 1e6;
                eprintln!("[lf2-desktop] got the game data, {megabytes:.2} MB are still to come");
            }
            self.is_playable = true;
            if !self.fetch(others, &parts)? {
                continue;
            }
            for part in &parts {
                let kept = self.order.store.finish(&part.set, &part.content);
                kept.map_err(|err| self.cannot_keep(&err))?;
            }
            let seconds = begin.elapsed().as_secs_f64();
            let megabytes = (first + then) as f64 / 1e6;
            eprintln!("[lf2-desktop] got {megabytes:.2} MB of files in {seconds:.1} s");
            self.order.shortcut.has_taken();
            return Ok(());
        }
    }

    fn cannot_keep(&self, err: &StreamError) -> String {
        eprintln!("[lf2-desktop] {err}");
        "The files cannot be written (see log).".into()
    }

    /// Gets the manifest of `set`, and the list for other editions if somebody has it.
    fn describe(&mut self, set: ShareSet) -> Result<Part, String> {
        let edition = set.edition().to_owned();
        loop {
            let (from, text) = self.text(&Want::Manifest, &set)?;
            let Ok(manifest) = SharedManifest::from_peer(&text, &edition) else {
                self.leave_out(from, &format!("the manifest of {set}"));
                continue;
            };
            let (giver, guests) = match self.text(&Want::Guests, &set) {
                Ok((giver, text)) => (giver, GuestList::read(&text, &manifest).ok()),
                // The edition can be played without it.
                Err(_) if matches!(set, ShareSet::Edition(_)) => (from, None),
                Err(error) => return Err(error),
            };
            let manifest = match (&set, &guests) {
                // Whoever has all of the edition may send the whole manifest.
                (ShareSet::Guest(_), Some(guests)) => manifest.for_guest(guests),
                (ShareSet::Guest(_), None) => {
                    self.leave_out(giver, &format!("the list of {set}"));
                    continue;
                }
                (ShareSet::Edition(_), _) => manifest,
            };
            let content = Borrowed { manifest, guests };
            return Ok(Part { set, content, from });
        }
    }

    /// Asks somebody in the room, straight if possible. Also says whether it was.
    fn want(&mut self, want: &Want, set: &ShareSet) -> (bool, Result<Answer, Refusal>) {
        let Order {
            relay,
            shortcut,
            pass,
            except,
            ..
        } = &self.order;
        if !std::mem::take(&mut self.detour) {
            // Nothing is no reason to leave somebody out. The relay finds whoever has it.
            if let Some(answer) = shortcut.want(want, set, except) {
                return (true, Ok(answer));
            }
        }
        (false, relay.want(pass, want, set, except))
    }

    fn text(&mut self, want: &Want, set: &ShareSet) -> Result<(u64, Vec<u8>), String> {
        loop {
            let (is_direct, answer) = self.want(want, set);
            let text = answer.and_then(|answer| Ok((answer.from, answer.text()?)));
            match text {
                Ok(text) => {
                    self.failures = 0;
                    return Ok(text);
                }
                Err(_) if is_direct => self.detour = true,
                Err(refusal) => self.wait(&refusal, set)?,
            }
        }
    }

    /// Nobody is asked for anything more who gave something wrong.
    fn leave_out(&mut self, player: u64, what: &str) {
        eprintln!("[lf2-desktop] player {player} of the room gave something wrong: {what}");
        let except = &mut self.order.except;
        if !except.contains(&player) {
            if except.len() == MOST_EXCEPT {
                except.remove(0);
            }
            except.push(player);
        }
    }

    /// What has to come, one for each content. Files of the player that are the same are copied.
    fn missing(&self, parts: &[Part]) -> Vec<SharedFile> {
        let files = parts.iter().flat_map(|part| part.content.manifest.files());
        let mut seen = HashSet::new();
        let different = files.filter(|file| seen.insert(&file.sha256)).cloned();
        let different: Vec<SharedFile> = different.collect();
        let store = &self.order.store;
        let missing = store.missing(&different).into_iter().filter(|file| {
            let own = self.own.get(&file.sha256);
            let bytes = own.and_then(|(own, folder)| folder.read(own));
            bytes.is_none_or(|bytes| store.put(file, &bytes).is_err())
        });
        missing.cloned().collect()
    }

    /// Gets `files`. They come from any of `parts`, and from whoever has those. Returns `false` if a
    /// manifest turns out to be wrong.
    fn fetch(&mut self, mut files: Vec<SharedFile>, parts: &[Part]) -> Result<bool, String> {
        while !files.is_empty() {
            self.sort(&mut files);
            let next = &files[0].sha256;
            let holds = |part: &&Part| {
                let mut files = part.content.manifest.files().iter();
                files.any(|file| file.sha256 == *next)
            };
            let Some(part) = parts.iter().find(holds) else {
                return Ok(false);
            };
            // One request is about one set.
            let named = part.content.manifest.files().iter();
            let named: HashSet<&str> = named.map(|file| file.sha256.as_str()).collect();
            let (mut mine, rest): (Vec<_>, Vec<_>) = files
                .into_iter()
                .partition(|file| named.contains(file.sha256.as_str()));
            let in_match = lock(&self.desk).in_match;
            let most = if in_match {
                MOST_BATCH_IN_MATCH
            } else {
                MOST_BATCH
            };
            let batch = batch_of(&mine, self.batch.min(most));
            let later = mine.split_off(batch);
            let missing = self.fetch_batch(mine, &part.set)?;
            let Some(missing) = missing else {
                self.leave_out(part.from, &format!("the manifest of {}", part.set));
                return Ok(false);
            };
            files = missing.into_iter().chain(later).chain(rest).collect();
        }
        Ok(true)
    }

    /// Puts what the game wants to have first at the beginning.
    fn sort(&self, files: &mut [SharedFile]) {
        let first = &lock(&self.desk).first;
        let place = |file: &SharedFile| first.get(&file.sha256).copied().unwrap_or(usize::MAX);
        files.sort_by_cached_key(|file| (place(file), rank(&file.path)));
    }

    /// Asks for `batch` once, and returns what of it did not come. There is `None` if the manifest
    /// that it is from makes no sense.
    fn fetch_batch(
        &mut self,
        batch: Vec<SharedFile>,
        set: &ShareSet,
    ) -> Result<Option<Vec<SharedFile>>, String> {
        let names = batch.iter().map(|file| file.sha256.clone()).collect();
        let begin = Instant::now();
        let (is_direct, answer) = self.want(&Want::Files(names), set);
        let answer = match answer {
            Ok(answer) => answer,
            Err(refusal) => {
                self.wait(&refusal, set)?;
                return Ok(Some(batch));
            }
        };
        let (from, count, mut missing) = (answer.from, batch.len(), batch);
        let (mut records, mut bytes) = (answer.files(), 0);
        let broken = loop {
            if self.called_off.load(Ordering::Relaxed) {
                return Err(String::new());
            }
            let (sha256, content) = match records.next_file() {
                Ok(Some(record)) => record,
                Ok(None) => break None,
                // What has come so far is still good.
                Err(err) => break Some(err),
            };
            let Some(at) = missing.iter().position(|file| file.sha256 == sha256) else {
                self.leave_out(from, "a file that nobody wanted");
                break None;
            };
            match self.order.store.put(&missing[at], &content) {
                Ok(()) => {
                    missing.remove(at);
                    bytes += content.len();
                    self.order.shortcut.traffic().took(is_direct, content.len());
                    let mut desk = lock(&self.desk);
                    desk.progress.have += content.len();
                    if self.is_playable {
                        desk.arrived.push((sha256, content));
                    }
                }
                Err(err @ StreamError::Io(_)) => return Err(self.cannot_keep(&err)),
                Err(StreamError::Sha256Mismatch { .. }) => {
                    self.leave_out(from, &missing[at].path);
                    break None;
                }
                Err(err) => {
                    eprintln!("[lf2-desktop] {err}");
                    return Ok(None);
                }
            }
        };
        self.detour = is_direct && broken.is_some();
        if missing.len() < count {
            self.failures = 0;
            self.keep_pace(bytes, begin.elapsed().as_secs_f64());
        } else if self.detour {
            // The relay is there at once.
        } else if let Some(err) = broken {
            self.wait(&Refusal::Failed(err.to_string()), set)?;
        } else {
            self.leave_out(from, "nothing of what it was asked for");
        }
        Ok(Some(missing))
    }

    /// Asks for more or less the next time, after so many bytes took so many seconds.
    fn keep_pace(&mut self, bytes: usize, seconds: f64) {
        let speed = bytes as f64 / seconds.max(0.001);
        let wanted = (speed * BATCH_TIME) as usize;
        self.batch = wanted.clamp(FIRST_BATCH / 4, MOST_BATCH.min(MOST_BYTES));
        self.report(|progress| {
            // The last few requests count most.
            let speed = progress.speed.map_or(speed, |old| old * 0.7 + speed * 0.3);
            progress.speed = Some(speed);
            progress.trouble.clear();
        });
    }

    /// Waits before the next try, or gives up with a reason for the player.
    fn wait(&mut self, refusal: &Refusal, set: &ShareSet) -> Result<(), String> {
        let (pause, trouble) = match refusal {
            Refusal::NoSeat => return Err("The seat in the room is gone.".into()),
            Refusal::UsedUp(seconds) => {
                let minutes = seconds.div_ceil(60);
                return Err(format!("The relay passes no more on for {minutes} min."));
            }
            // Somebody else has their turn, which says nothing about whether this works out.
            Refusal::Busy(seconds) => (
                Duration::from_secs(*seconds),
                "Waiting for a turn...".to_owned(),
            ),
            Refusal::Nobody | Refusal::Gone => {
                self.failures += 1;
                if self.failures >= PATIENCE / 2 {
                    return Err(format!("Nobody in the room can give {set}."));
                }
                (
                    self.order.pause,
                    "Looking for somebody who has it...".to_owned(),
                )
            }
            Refusal::Failed(err) => {
                eprintln!("[lf2-desktop] files of {set}: {err}");
                self.failures += 1;
                if self.failures >= PATIENCE {
                    return Err("The files do not get through (see log).".into());
                }
                (
                    self.order.pause,
                    "The connection broke. Trying again...".to_owned(),
                )
            }
        };
        self.report(|progress| progress.trouble = trouble);
        self.rest(pause)
    }

    /// Lets `pause` pass, unless nobody waits for the files any more.
    fn rest(&self, pause: Duration) -> Result<(), String> {
        let until = Instant::now() + pause;
        loop {
            if self.called_off.load(Ordering::Relaxed) {
                return Err(String::new());
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{channel, Receiver};

    use lf2_core::constants::Edition;
    use lf2_testkit::wait::poll_until;
    use serde_json::json;

    use super::*;
    use crate::file_relay_double::{give, serve, Answer, Request};
    use crate::library::tests::write_packed;

    /// A folder for a test, and libraries in it.
    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let place = format!("lf2_borrow_{name}_{}", std::process::id());
            let place = std::env::temp_dir().join(place);
            let _ = fs::remove_dir_all(&place);
            Self(place)
        }

        fn library(&self, name: &str, editions: &[&str], weapon_hp: u32) -> Library {
            write_packed(&self.0.join(name), editions, weapon_hp);
            Library::new(self.0.join(name), Edition::Vanilla, None)
        }

        /// Somebody who has nothing of what the tests are about.
        fn player(&self) -> Library {
            let borrowed = self.0.join("borrowed");
            Library::new(self.0.join("own"), Edition::Vanilla, Some(borrowed))
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Starts to get `sets` for `library`. `answer` is the relay, whose requests are returned.
    fn borrow(
        library: &Library,
        sets: &[&str],
        mut answer: impl FnMut(&Request) -> Answer + Send + 'static,
    ) -> (Borrowing, Receiver<Request>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = FileRelay::new(&listener.local_addr().unwrap().to_string());
        let (sender, requests) = channel();
        serve(listener, move |request| {
            let answer = answer(&request);
            let _ = sender.send(request);
            answer
        });
        let order = Order {
            relay,
            shortcut: Shortcut::default(),
            pass: "seat".into(),
            sets: sets.iter().map(|set| set.parse().unwrap()).collect(),
            except: vec![9],
            library: library.clone(),
            store: library.borrowed().unwrap().clone(),
            pause: Duration::from_millis(1),
        };
        (Borrowing::start(order), requests)
    }

    fn ends(borrowing: &Borrowing) -> Result<(), String> {
        poll_until("the files", || borrowing.progress().end)
    }

    /// How many files were asked for, and how often.
    fn asked(requests: &Receiver<Request>) -> (usize, usize) {
        let files = requests.try_iter().filter_map(|request| {
            assert_eq!(
                (request.path.as_str(), request.key.as_str()),
                ("want", "seat")
            );
            assert!(request.excepts(9));
            match request.want().0 {
                Want::Files(names) => Some(names.len()),
                _ => None,
            }
        });
        files.fold((0, 0), |(files, times), more| (files + more, times + 1))
    }

    fn weapon(library: &Library) -> Vec<u8> {
        let mut vfs = lf2_core::vfs::MemoryVfs::new();
        assert!(library.mount(Edition::Kate3, &mut vfs).unwrap().borrowed);
        vfs.read_file("data/hoe.dat").unwrap().to_vec()
    }

    #[test]
    fn what_is_here_already_does_not_come_again() {
        let place = Place::new("again");
        let theirs = place.library("theirs", &["ver3", "ntsd"], 1);
        let others = place.library("others", &["ver3"], 2);
        let player = place.player();
        let sets = ["ver3", "guest:ntsd"];
        let (borrowing, requests) = borrow(&player, &sets, {
            let theirs = theirs.clone();
            move |request| give(&theirs, 1, request)
        });
        assert_eq!(ends(&borrowing), Ok(()));
        let progress = borrowing.progress();
        assert!(
            progress.all > 0 && progress.have == progress.all,
            "{progress:?}"
        );
        assert!(progress.speed.unwrap() > 0.0 && progress.trouble.is_empty());
        // The two editions of the test are the same files.
        let (found, _) = theirs.open(&"ver3".parse().unwrap()).unwrap();
        let different: HashSet<_> = found.manifest.files().iter().map(|f| &f.sha256).collect();
        assert_eq!(asked(&requests).0, different.len());
        for set in sets {
            assert!(player.has(&set.parse().unwrap()), "{set}");
        }
        assert_eq!(player.lends(), sets.map(|set| set.parse().unwrap()));
        let first = weapon(&player);

        // The room plays another version of it, in which one file is different.
        let (borrowing, requests) =
            borrow(&player, &["ver3"], move |request| give(&others, 1, request));
        assert_eq!(ends(&borrowing), Ok(()));
        assert_eq!(asked(&requests), (1, 1));
        assert_ne!(weapon(&player), first);

        // Somebody who plays another edition of these files needs nothing but the manifest.
        write_packed(&place.0.join("own"), &["vanilla"], 1);
        fs::remove_dir_all(place.0.join("borrowed")).unwrap();
        let (borrowing, requests) =
            borrow(&player, &["ver3"], move |request| give(&theirs, 1, request));
        assert_eq!(ends(&borrowing), Ok(()));
        assert_eq!(asked(&requests), (0, 0));
        assert_eq!(weapon(&player), first);
    }

    #[test]
    fn what_came_before_the_line_broke_is_kept() {
        let place = Place::new("broken");
        let theirs = place.library("theirs", &["ver3"], 1);
        let player = place.player();
        let mut times = 0;
        let (borrowing, requests) = borrow(&player, &["ver3"], move |request| {
            let mut answer = give(&theirs, 1, request);
            if matches!(request.want().0, Want::Files(_)) {
                times += 1;
                match times {
                    1 => answer.cut = Some(answer.body.len() / 2),
                    2 => {
                        answer = Answer::json(503, json!({"error": "busy"}));
                        answer.headers = "Retry-After: 1\r\n".into();
                    }
                    _ => {}
                }
            }
            answer
        });
        assert_eq!(ends(&borrowing), Ok(()));
        let requests: Vec<Request> = requests.try_iter().collect();
        let files = requests
            .iter()
            .filter_map(|request| match request.want().0 {
                Want::Files(names) => Some(names),
                _ => None,
            });
        let files: Vec<Vec<String>> = files.collect();
        assert!((1..files[0].len()).contains(&files[1].len()), "{files:?}");
        assert_eq!(files[1], files[2]);
        let came = files[0].iter().filter(|name| !files[1].contains(name));
        assert!(came.count() > 0);
        weapon(&player);
    }

    #[test]
    fn whoever_gives_something_wrong_is_not_asked_again() {
        let place = Place::new("wrong");
        let theirs = place.library("theirs", &["ver3"], 1);
        let player = place.player();
        let (borrowing, requests) = borrow(&player, &["ver3"], move |request| {
            // One has a manifest without sense, one sends other files than it says, and one has
            // none of them.
            let (wanted, _) = request.want();
            let mut answer = give(&theirs, 4, request);
            match wanted {
                Want::Manifest if !request.excepts(1) => Answer::given(1, b"{}".to_vec()),
                Want::Files(_) if !request.excepts(2) => {
                    *answer.body.last_mut().unwrap() ^= 1;
                    Answer::given(2, answer.body)
                }
                Want::Files(_) if !request.excepts(3) => Answer::given(3, Vec::new()),
                _ => answer,
            }
        });
        assert_eq!(ends(&borrowing), Ok(()));
        let last = requests.try_iter().last().unwrap();
        for player in [1, 2, 3, 9] {
            assert!(last.excepts(player), "{player}");
        }
        assert!(!last.excepts(4));
        weapon(&player);
    }

    /// The SHA-256 of a file only says that it is the one of the manifest.
    #[test]
    fn a_manifest_with_a_file_that_the_engine_cannot_open_is_of_no_use() {
        let place = Place::new("unusable");
        let theirs = place.library("theirs", &["ver3"], 1);
        let liar = place.library("liar", &["ver3"], 1);
        spoil(&place.0.join("liar"));
        let player = place.player();
        let (borrowing, requests) = borrow(&player, &["ver3"], move |request| {
            if request.excepts(1) {
                give(&theirs, 2, request)
            } else {
                give(&liar, 1, request)
            }
        });
        assert_eq!(ends(&borrowing), Ok(()));
        assert!(requests.try_iter().last().unwrap().excepts(1));
        weapon(&player);
    }

    /// Turns a file of the edition in `dist` into a picture that is cut off, and the manifest with it.
    fn spoil(dist: &Path) {
        let path = dist.join("manifests/ver3.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let bytes = b"BM and nothing else";
        let sha256 = lf2_stream::sha256_hex(bytes);
        fs::write(dist.join("cas/spoiled.bmp"), bytes).unwrap();
        manifest["files"]["data/a.bmp"] = json!({
            "url": "cas/spoiled.bmp", "size": bytes.len(), "compressedSize": bytes.len(),
            "sha256": sha256,
        });
        fs::write(path, manifest.to_string()).unwrap();
    }

    #[test]
    fn the_player_hears_why_nothing_comes() {
        let place = Place::new("nothing");
        let player = place.player();
        let refused = |status, error: &'static str| {
            let (borrowing, _) = borrow(&player, &["ver3"], move |_| {
                let mut answer = Answer::json(status, json!({"error": error}));
                answer.headers = "Retry-After: 130\r\n".into();
                answer
            });
            ends(&borrowing).unwrap_err()
        };
        assert_eq!(refused(404, "nobody"), "Nobody in the room can give ver3.");
        assert_eq!(refused(401, "pass"), "The seat in the room is gone.");
        assert_eq!(
            refused(429, "hour"),
            "The relay passes no more on for 3 min."
        );
        let failed = "The files do not get through (see log).";
        assert_eq!(refused(400, "body"), failed);
        assert!(!place.0.join("borrowed").exists());
    }

    #[test]
    fn files_come_in_the_order_of_their_use() {
        let file = |path: &str, packed| SharedFile {
            path: path.into(),
            name: path.into(),
            sha256: String::new(),
            size: packed,
            packed,
        };
        let paths = [
            "data/data.txt",
            "bg/a.dat",
            "data/m_ok.wav",
            "c.bmp",
            "data/m_6.wav",
        ];
        assert_eq!(paths.map(rank), [0, 0, 1, 1, 2]);
        assert_eq!(["data/mn10.wav", "data/mangekyou.wav"].map(rank), [2, 1]);
        let files = [file("a", 60), file("b", 40), file("c", 1), file("d", 500)];
        assert_eq!(batch_of(&files, 100), 2);
        assert_eq!(batch_of(&files, 101), 3);
        // What is longer than that goes alone.
        assert_eq!(batch_of(&files[3..], 100), 1);
        assert_eq!(batch_of(&vec![file("a", 1); 300], 1000), MOST_FILES);
        let half = Progress {
            have: 50,
            all: 250,
            speed: Some(10.0),
            ..Progress::default()
        };
        assert_eq!(half.seconds_left(), Some(20.0));
    }
}
