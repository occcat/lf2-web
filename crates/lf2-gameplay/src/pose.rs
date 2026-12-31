//! Which of their frames an attack puts somebody from another edition into.
//!
//! An attack names a frame of its victim by number, and so do the rules for ice and fire. That only
//! works within an edition: 396 is the victim of a grab in NTSD and somebody on fire in Kate's
//! editions, 200 is ice there and a drain of MP in NTSD. Between two editions the number stands for
//! what it means where the attack comes from, and [`Pose::of_victim`] looks for the same thing among
//! the frames of the victim. Both only depend on what has been loaded, so a tick that is played again
//! comes to the same end.

use crate::object::Object;
use lf2_core::{FileIdx, MAX_FRAMES, STATE_DRINKING, STATE_ICE};
use lf2_data::{AssetDb, FileDef, FrameDef};

/// The first frame of ice in all editions but NTSD, where it is a drain of MP.
pub(crate) const ICE: u32 = 200;
/// The first frame of being on fire, in all editions.
pub(crate) const FIRE: u32 = 203;
/// Where a grab of all editions begins for the one who is held.
const HELD: u32 = 130;
/// A short stagger, in all editions.
const STAGGER: u32 = 220;
/// Whoever gets to a number like this leaves the fight. A fighter with a player goes on instead.
const OUT: u32 = 1000;
/// As long as somebody of the original stays in the ice, with the frames before and after it.
const ICE_TICKS: i32 = 96;
/// For how much of that the ice forms and breaks. The original has a frame of its own for either. In the
/// first a blow does the same as without ice, and in the last there is none that hits.
const FORMING: i32 = 3;
const BREAKING: i32 = 2;
/// The counter of somebody who drinks as they stand. It is always lower than that of somebody frozen,
/// so a blow that makes them stagger does not look like ice.
const DRINKING_COUNT: i32 = -ICE_TICKS - 3;

/// What becomes of a victim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Pose {
    /// A frame of their own.
    pub frame: u32,
    /// MP that they lose. In NTSD a frame of the victim takes them.
    mp: i32,
    /// For how long they stay in it, if that is longer than their edition says.
    ticks: i32,
}

impl Pose {
    const fn new(frame: u32) -> Self {
        Self {
            frame,
            mp: 0,
            ticks: 0,
        }
    }

    const fn drain(mp: i32) -> Self {
        Self {
            mp,
            ..Self::new(STAGGER)
        }
    }

    /// Where a victim goes whom somebody or something of `by` puts into `frame`. Nowhere if they have
    /// nothing like it. Within an edition it is always that frame, whether they have it or not.
    pub fn of_victim(db: &AssetDb, by: FileIdx, victim: FileIdx, frame: u32) -> Option<Self> {
        let same = Self::new(frame);
        let (Some(from), Some(file)) = (db.file(by), db.file(victim)) else {
            return Some(same);
        };
        if from.guest == file.guest {
            return Some(same);
        }
        let ninja = db.home_edition(by).is_ntsd();
        let pose = match frame {
            0 | 130..=144 | 180..=191 | 203..=206 | 212 | 215 | 219..=231 => same,
            200..=202 if !ninja => Self::ice(file),
            // The fire of Kate's editions, which the others only have as 203.
            393..=398 if !ninja => {
                if db.home_edition(victim).is_kate() {
                    same
                } else {
                    Self::new(FIRE)
                }
            }
            200 | 201 if ninja => Self::drain(45),
            // Neji's strike.
            390 | 391 if ninja => Self::drain(500),
            // The same as 130, but nobody sees them.
            396 if ninja => Self::new(HELD),
            // Itachi and Kakashi make people disappear.
            397..=399 if ninja => Self::new(OUT),
            _ => return None,
        };
        let fits = match pose.frame {
            OUT => true,
            130..=144 => (file.frames.get(pose.frame as usize)).is_some_and(|f| f.cpoint.kind == 2),
            own => file.frames.is_present(own as i32),
        };
        fits.then_some(pose)
    }

    /// Fighters of NTSD cannot freeze. They stay in a stagger for as long as the ice lasts, see
    /// [`Object::is_frozen_in`].
    fn ice(victim: &FileDef) -> Self {
        let has_ice = |frame| (victim.frames.get(frame)).is_some_and(|f| f.state == STATE_ICE);
        if (200..=202).any(has_ice) {
            Self::new(ICE)
        } else {
            Self {
                ticks: ICE_TICKS,
                ..Self::new(STAGGER)
            }
        }
    }

    pub fn strike(self, victim: &mut Object) {
        victim.put_into(self.frame);
        let loss = victim.mp.clamp(0, self.mp);
        victim.mp -= loss;
        victim.mp_used = victim.mp_used.wrapping_add(loss as u32);
    }

    /// The same for a blow, after which the frame begins from the start.
    pub fn strike_afresh(self, victim: &mut Object) {
        self.strike(victim);
        victim.wait_counter = -self.ticks;
    }

    /// The same for a frame of whoever holds or throws somebody. It may be negative, which turns the
    /// victim around. Without anything like it the victim stays as they are.
    pub fn of_held(db: &AssetDb, by: FileIdx, victim: FileIdx, vaction: i32) -> Option<Self> {
        let frame = vaction.unsigned_abs();
        if frame as usize >= MAX_FRAMES {
            return Some(Self::new(frame));
        }
        Self::of_victim(db, by, victim, frame)
    }

    /// Whether a victim can go along with a grab that begins on that frame of `by`. The trees of NTSD
    /// only take hold of people to let them jump through, which nobody else has a frame for. They would
    /// be held anew in every tick instead. No other edition has anything like it.
    pub fn follows(db: &AssetDb, by: FileIdx, victim: FileIdx, catching: u32) -> bool {
        if !db.home_edition(by).is_ntsd() {
            return true;
        }
        let from = db.file(by);
        let frame = from.and_then(|file| file.frames.get(catching as usize));
        frame.is_none_or(|frame| {
            let point = &frame.cpoint;
            point.kind != 1 || Self::of_held(db, by, victim, point.vaction).is_some()
        })
    }
}

impl Object {
    /// Whether they are frozen without a frame for it. Only a stagger that ice causes begins with a
    /// counter below zero, and it ends when that comes to zero.
    pub(crate) const fn is_frozen_in(&self, frame: u32) -> bool {
        frame == STAGGER && self.wait_counter < 0 && self.wait_counter >= -ICE_TICKS
    }

    /// The same once the ice is solid, when a blow breaks it and makes them fall.
    pub(crate) const fn is_solid_in(&self, frame: u32) -> bool {
        self.is_frozen_in(frame) && self.wait_counter >= FORMING - ICE_TICKS
    }

    /// Whether the ice breaks by itself, after which they fall. Nobody can hit them from then on.
    pub(crate) const fn breaks_out(&self) -> bool {
        self.is_frozen_in(self.frame_id1) && self.wait_counter >= -BREAKING
    }

    /// Goes to a frame that somebody else decides on. What a drink or the ice has left of a counter
    /// below zero ends here, or else a short stagger would be ice.
    pub(crate) fn put_into(&mut self, frame: u32) {
        self.frame_id1 = frame;
        if frame == STAGGER {
            self.wait_counter = self.wait_counter.max(0);
        }
    }

    /// The frame that says what their keys do and where it moves them. There is none in the ice, whose
    /// own frames do neither in the other editions. Most fighters of NTSD can leave a stagger by a key.
    pub(crate) fn frame_in_control<'a>(&self, file: &'a FileDef) -> Option<&'a FrameDef> {
        let frame = file.frames.get(self.frame_id1 as usize);
        frame.filter(|_| !self.is_frozen_in(self.frame_id1))
    }

    /// Whether they drink without a frame for it, which they do as they stand.
    pub(crate) const fn drinks_in(&self, frame: u32) -> bool {
        frame == 0 && self.wait_counter < -ICE_TICKS
    }

    /// Begins to drink. Whoever is in the air falls instead, as all do who stand there.
    pub(crate) fn drink_without_frame(&mut self) {
        (self.frame_id1, self.frame_id2, self.wait_counter) = (0, 0, DRINKING_COUNT);
    }

    /// Starts the counter again, which goes on until next time. Without a bottle there is none.
    pub(crate) fn go_on_drinking(&mut self) {
        if self.drinks_in(self.frame_id1) {
            self.wait_counter = DRINKING_COUNT;
        }
    }

    /// The state of one of their frames, or of what they do without a frame for it.
    pub(crate) const fn state_in(&self, frame: u32, state: u32) -> u32 {
        if self.is_frozen_in(frame) {
            STATE_ICE
        } else if self.drinks_in(frame) {
            STATE_DRINKING
        } else {
            state
        }
    }
}
