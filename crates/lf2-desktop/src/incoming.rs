//! Files that come from the others while their room is played already: where the engine looks for
//! them, which of them the next match cannot do without, and what is of use after that.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use lf2_app::asset_query::{BattleQuery, RoomAssets};
use lf2_app::Lf2App;
use lf2_core::constants::Edition;
use lf2_core::vfs::MemoryVfs;
use lf2_stream::{BorrowedStore, ShareSet, SharedFile};

use crate::borrow::{Borrowing, Order, Progress};
use crate::library::{places, Parts};

/// One content, which several files may have.
struct Content {
    file: SharedFile,
    /// Where the engine looks for it.
    paths: Vec<String>,
}

/// See the [module](self).
pub struct Incoming {
    sets: Vec<ShareSet>,
    pass: String,
    store: BorrowedStore,
    files: Borrowing,
    /// What the sets consist of, and the same by SHA-256 and by path.
    parts: Option<Parts>,
    contents: HashMap<String, Content>,
    sha256: HashMap<String, String>,
    /// The match that `assets` are for, and who plays along in the room.
    next: Option<(BattleQuery, Vec<Edition>)>,
    assets: RoomAssets,
    in_match: bool,
    /// Something came that [`Self::arrange`] has not seen yet.
    has_news: bool,
    /// How many bytes are there, and how many it takes: of everything, and of what the next match
    /// cannot do without.
    all: (usize, usize),
    opening: (usize, usize),
}

impl Incoming {
    pub fn start(order: Order) -> Self {
        Self {
            sets: order.sets.clone(),
            pass: order.pass.clone(),
            store: order.store.clone(),
            files: Borrowing::start(order),
            parts: None,
            contents: HashMap::new(),
            sha256: HashMap::new(),
            next: None,
            assets: RoomAssets::default(),
            in_match: false,
            has_news: false,
            all: (0, 0),
            opening: (0, 0),
        }
    }

    /// Whether it is about `sets` in any order, for the seat that `pass` stands for.
    pub fn is_for(&self, sets: &[ShareSet], pass: &str) -> bool {
        let same = self.sets.len() == sets.len() && sets.iter().all(|set| self.sets.contains(set));
        same && self.pass == pass
    }

    /// How far it is. Once there are [parts](Progress::parts), this is about all of their files and
    /// not only about those that were missing at first.
    pub fn progress(&self) -> Progress {
        let mut progress = self.files.progress();
        if self.parts.is_some() {
            (progress.have, progress.all) = self.all;
        }
        progress
    }

    /// What the sets consist of, if that has changed since the last call.
    pub fn take_parts(&mut self) -> Option<Parts> {
        let parts = self.files.progress().parts?;
        if (self.parts.as_ref()).is_some_and(|old| Arc::ptr_eq(old, &parts)) {
            return None;
        }
        self.contents.clear();
        self.sha256.clear();
        for (path, file) in places(&parts) {
            self.sha256.insert(path.clone(), file.sha256.clone());
            let content = self.contents.entry(file.sha256.clone());
            let content = content.or_insert_with(|| Content {
                file: file.clone(),
                paths: Vec::new(),
            });
            content.paths.push(path);
        }
        self.next = None;
        self.has_news = true;
        self.parts = Some(parts.clone());
        Some(parts)
    }

    /// Gives the game what is on the disk but not in `vfs` yet, for example because the connection
    /// broke in between. Returns how many files that makes.
    pub fn catch_up(&mut self, vfs: &mut MemoryVfs) -> usize {
        let mut count = 0;
        for Content { file, paths } in self.contents.values() {
            if paths.iter().all(|path| vfs.exists(path)) {
                continue;
            }
            if let Some(bytes) = self.store.read(file) {
                count += write(vfs, paths, &bytes);
            }
        }
        self.has_news = true;
        count
    }

    /// Gives the game what has come since the last call. Returns how many files that makes.
    pub fn deliver(&mut self, vfs: &mut MemoryVfs) -> usize {
        let mut count = 0;
        for (sha256, bytes) in self.files.take_arrived() {
            if let Some(content) = self.contents.get(&sha256) {
                count += write(vfs, &content.paths, &bytes);
                self.has_news = true;
            }
        }
        count
    }

    /// Asks for the files in the order in which `app` needs them for the match `next`, or for the
    /// one that is running. Says how far those are that the next match cannot do without, unless
    /// all of them are here.
    pub fn arrange(
        &mut self,
        app: &Lf2App,
        next: Option<BattleQuery>,
        in_match: bool,
    ) -> Option<Progress> {
        self.files.set_in_match(in_match);
        self.parts.as_ref()?;
        let next = next.map(|next| (next, app.guests().collect()));
        let is_other = next.is_some() && next != self.next;
        if let Some(next) = next.filter(|_| is_other) {
            self.assets = app.room_assets(&next.0);
            self.next = Some(next);
        }
        let has_begun = std::mem::replace(&mut self.in_match, in_match) != in_match;
        if std::mem::take(&mut self.has_news) || is_other || has_begun {
            self.sort(app);
            self.count(&app.vfs);
        }
        let (have, all) = self.opening;
        (have < all).then(|| Progress {
            have,
            all,
            ..self.files.progress()
        })
    }

    fn sort(&self, app: &Lf2App) {
        // It knows by now who has come and what follows.
        let running = self.in_match.then(|| app.wanted_files());
        let RoomAssets {
            page,
            opening,
            later,
        } = &self.assets;
        let paths = running.iter().flatten();
        let paths = paths.chain(page).chain(opening).chain(later);
        let wanted = paths.filter_map(|path| self.sha256.get(path).cloned());
        self.files.want_first(wanted);
    }

    fn count(&mut self, vfs: &MemoryVfs) {
        let sum = |contents: &mut dyn Iterator<Item = &Content>| {
            contents.fold((0, 0), |(have, all), Content { file, paths }| {
                let is_here = paths.iter().all(|path| vfs.exists(path));
                let here = if is_here { file.packed } else { 0 };
                (have + here, all + file.packed)
            })
        };
        let opening = self.assets.opening.iter();
        let opening: HashSet<&String> = opening
            .filter_map(|path| self.sha256.get(path.as_str()))
            .collect();
        let mut opening = opening
            .into_iter()
            .filter_map(|sha256| self.contents.get(sha256));
        self.opening = sum(&mut opening);
        self.all = sum(&mut self.contents.values());
    }
}

/// Returns how many of `paths` were not there before.
fn write(vfs: &mut MemoryVfs, paths: &[String], bytes: &[u8]) -> usize {
    let new: Vec<&String> = paths.iter().filter(|path| !vfs.exists(path)).collect();
    for path in &new {
        vfs.write_file(path, bytes.to_vec());
    }
    new.len()
}
