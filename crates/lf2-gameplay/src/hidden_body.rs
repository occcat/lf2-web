//! A second body of fighters that only the attacks of NTSD find.
//!
//! In NTSD most frames of a fighter have it, 80000 pixels below the one that is drawn. Many grabs,
//! projectiles and walls only reach for that one, so that they get hold of fighters and of nothing
//! else. The fighters of the other editions have no such body, and all of this would pass through
//! them. They get one here, for attacks of NTSD only. Everything else is as in the files.
//!
//! It only depends on what has been loaded and on the frame, so there is nothing to keep.

use lf2_core::{
    FileIdx, STATE_ATTACKING, STATE_DASHING, STATE_DEFEND, STATE_DRINKING, STATE_JUMPING,
    STATE_PICKED_CAUGHT, STATE_RUNNING, STATE_STANDING, STATE_WALKING, TYPE_CHARACTER,
};
use lf2_data::{AssetDb, Bdy, FrameDef};

/// Where nearly all of those bodies are, from the center of the frame, and how large.
const BODY: Bdy = Bdy {
    kind: 0,
    x: -18,
    y: 79_921,
    w: 43,
    h: 62,
};

/// Whether the body can be hit where the object is drawn. Kate hides somebody by leaving the body out or
/// by moving it above or to the left of the picture.
pub(crate) fn is_in_picture(body: &Bdy) -> bool {
    body.x + body.w > 0 && body.y + body.h > 0
}

/// Whether hidden bodies matter at all: NTSD and another edition take part.
pub(crate) fn may_be_found(db: &AssetDb) -> bool {
    let mut guests = db.guests.iter();
    guests.any(|guest| guest.edition.is_ntsd() != db.edition.is_ntsd())
}

/// Whether the attacks of an object find the hidden body of somebody from another edition.
pub(crate) fn is_found_by(db: &AssetDb, attacker: FileIdx) -> bool {
    db.home_edition(attacker).is_ntsd()
}

/// The hidden body of somebody from another edition than NTSD, in the coordinates of the frame.
///
/// They have it in the states in which most bodies in NTSD come with one. Whoever is hurt, lies on the
/// ground or is busy with something else has none, and neither has anybody whose own body cannot be
/// hit where they are.
pub(crate) fn hidden_body(db: &AssetDb, victim: FileIdx, frame: &FrameDef) -> Option<Bdy> {
    let file = db.file(victim)?;
    if file.obj_type != TYPE_CHARACTER || db.home_edition(victim).is_ntsd() {
        return None;
    }
    let drawn = frame
        .bdys(&file.frames)
        .iter()
        .find(|&body| is_in_picture(body))?;
    matches!(
        frame.state,
        STATE_STANDING
            | STATE_WALKING
            | STATE_RUNNING
            | STATE_ATTACKING
            | STATE_JUMPING
            | STATE_DASHING
            | STATE_DEFEND
            | STATE_PICKED_CAUGHT
            | STATE_DRINKING
    )
    .then(|| Bdy {
        // A hostage stays a hostage.
        kind: drawn.kind,
        x: frame.centerx + BODY.x,
        y: frame.centery + BODY.y,
        ..BODY
    })
}
