//! Gives files to the others in an online room. Each request has a thread of its own, so that the game
//! goes on meanwhile.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use lf2_direct::Given;
use lf2_stream::relay::MOST_BYTES;
use lf2_stream::share::RECORD_HEAD;
use lf2_stream::{
    record_head, Borrowed, BorrowedStore, FileRelay, Refusal, ShareSet, SharedFile, Want,
};

use crate::direct::Traffic;
use crate::library::Library;

/// How many requests are answered at once. The relay lets a room have two.
const MOST_AT_ONCE: usize = 4;

/// How much goes straight to somebody in one answer, unless the first file is longer. Whoever asks
/// counts the same way: what is missing of less than that is not here.
const MOST_DIRECTLY: usize = 1 << 20;

/// The way that an answer takes.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Through {
    Relay,
    DirectWay,
}

/// A set of files that can be handed over.
pub(crate) struct Shelf {
    content: Borrowed,
    store: BorrowedStore,
    /// By SHA-256.
    files: HashMap<String, SharedFile>,
}

impl Shelf {
    pub(crate) fn open(library: &Library, set: &ShareSet) -> Option<Self> {
        let (content, store) = library.open(set)?;
        let files = content.manifest.files().iter();
        let files = files
            .map(|file| (file.sha256.clone(), file.clone()))
            .collect();
        Some(Self {
            content,
            store,
            files,
        })
    }

    /// What answers `want`, of which so much goes `through`. There is nothing if it is not here.
    pub(crate) fn answer(&self, want: &Want, through: Through) -> Given {
        let text = |content: String| Given {
            content: content.into_bytes(),
            files: 0,
        };
        let names = match want {
            Want::Manifest => return text(self.content.manifest.to_json()),
            Want::Guests => {
                let guests = self.content.guests.as_ref();
                return guests.map_or_else(Given::default, |guests| text(guests.to_json()));
            }
            Want::Files(names) => names,
        };
        let (mut answer, mut size) = (Given::default(), 0);
        let files = names.iter().filter_map(|name| self.files.get(name));
        for (i, file) in files.enumerate() {
            size += file.packed;
            let fits = match through {
                Through::Relay => answer.content.len() + RECORD_HEAD + file.packed <= MOST_BYTES,
                Through::DirectWay => size <= MOST_DIRECTLY || i == 0,
            };
            if !fits {
                break; // The others are asked for again.
            }
            let Some(content) = self.store.read(file) else {
                eprintln!("[lf2-desktop] {} is damaged", file.path);
                continue;
            };
            if let Ok(head) = record_head(file) {
                answer.content.extend_from_slice(&head);
                answer.content.extend_from_slice(&content);
                answer.files += content.len();
            }
        }
        answer
    }
}

struct Shared {
    library: Library,
    relay: FileRelay,
    /// What can be given, once that is known.
    lends: OnceLock<Vec<ShareSet>>,
    /// What was asked for before.
    shelves: Mutex<HashMap<ShareSet, Option<Arc<Shelf>>>>,
    busy: AtomicUsize,
    traffic: Arc<Traffic>,
}

/// See the [module](self).
#[derive(Clone)]
pub struct Lender(Arc<Shared>);

impl Lender {
    /// Finds out what of `library` the others at `relay` can have.
    pub fn new(library: Library, relay: FileRelay, traffic: Arc<Traffic>) -> Self {
        let shared = Arc::new(Shared {
            library,
            relay,
            lends: OnceLock::new(),
            shelves: Mutex::default(),
            busy: AtomicUsize::new(0),
            traffic,
        });
        let theirs = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("lf2-lend".into())
            .spawn(move || {
                // Reading all the manifests takes a while. If nothing gets through, offering it
                // would only make the others wait.
                let lends = match theirs.relay.probe() {
                    Ok(_) => theirs.library.lends(),
                    Err(err) => {
                        eprintln!("[lf2-desktop] no files for the others: {err:?}");
                        Vec::new()
                    }
                };
                let _ = theirs.lends.set(lends);
            });
        if spawned.is_err() {
            let _ = shared.lends.set(Vec::new());
        }
        Self(shared)
    }

    /// What can be given, as soon as that is known.
    pub fn lends(&self) -> Option<&[ShareSet]> {
        self.0.lends.get().map(Vec::as_slice)
    }

    /// What somebody gets who asks straight. That may be for something that was never offered.
    pub fn answer(&self, want: &Want, set: &ShareSet) -> Given {
        let whole = ShareSet::Edition(set.edition().to_owned());
        let is_offered = |lends: &[ShareSet]| lends.contains(set) || lends.contains(&whole);
        if !self.lends().is_some_and(is_offered) {
            return Given::default();
        }
        let shelf = self.0.shelf(set);
        let answer = shelf.map(|shelf| shelf.answer(want, Through::DirectWay));
        answer.unwrap_or_default()
    }

    /// Gives what the relay asks for under the name `id`.
    pub fn give(&self, id: String) {
        let shared = Arc::clone(&self.0);
        if shared.busy.fetch_add(1, Ordering::Relaxed) >= MOST_AT_ONCE {
            shared.busy.fetch_sub(1, Ordering::Relaxed);
            return; // The relay asks somebody else.
        }
        let spawned = std::thread::Builder::new()
            .name("lf2-give".into())
            .spawn(move || {
                match shared.give(&id) {
                    // The other side is gone, or has found somebody else.
                    Ok(()) | Err(Refusal::Gone) => {}
                    Err(err) => eprintln!("[lf2-desktop] cannot give files: {err:?}"),
                }
                shared.busy.fetch_sub(1, Ordering::Relaxed);
            });
        if spawned.is_err() {
            self.0.busy.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

impl Shared {
    fn give(&self, id: &str) -> Result<(), Refusal> {
        let (want, set) = self.relay.wanted(id)?;
        let shelf = self.shelf(&set);
        let answer = shelf.map(|shelf| shelf.answer(&want, Through::Relay));
        let answer = answer.unwrap_or_default();
        self.relay.give(id, &answer.content)?;
        self.traffic.gave(false, answer.files);
        Ok(())
    }

    fn shelf(&self, set: &ShareSet) -> Option<Arc<Shelf>> {
        let mut shelves = self.shelves.lock().unwrap_or_else(PoisonError::into_inner);
        let shelf = shelves.entry(set.clone());
        let open = || Shelf::open(&self.library, set).map(Arc::new);
        shelf.or_insert_with(open).clone()
    }
}
