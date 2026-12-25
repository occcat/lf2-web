//! One small picture of every frame of every object, taken in the battle it was seen in.

use crate::expect::Body;
use crate::explore::FrameKey;
use crate::picture::{contact_sheet, Packed, Picture};
use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};
use lf2_render::Software794x550Renderer;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub const TILE: (usize, usize) = (100, 100);
/// Tiles per contact sheet, small enough to be looked at without shrinking.
const COLUMNS: usize = 15;
const ROWS: usize = 13;

/// How good a picture is for judging a frame by eye. Lower is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank {
    /// Something else is drawn over most of it.
    pub covered: bool,
    /// Taken while somebody else was being played.
    pub other: bool,
    /// Which match it is from, so that the choice does not depend on what finishes first.
    pub number: usize,
}

struct Tile {
    rank: Rank,
    state: u32,
    scale: i32,
    picture: Packed,
}

#[derive(Default)]
pub struct Album(Mutex<BTreeMap<FrameKey, Tile>>);

fn in_view(body: &Body) -> bool {
    let (centre_x, centre_y) = (body.x + body.cell.w / 2, body.y + body.cell.h / 2);
    (0..WINDOW_WIDTH).contains(&centre_x) && (0..WINDOW_HEIGHT).contains(&centre_y)
}

impl Album {
    fn tiles(&self) -> MutexGuard<'_, BTreeMap<FrameKey, Tile>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a picture of this frame would be an improvement.
    pub fn wants(&self, key: FrameKey, rank: Rank, body: &Body) -> bool {
        in_view(body) && self.tiles().get(&key).is_none_or(|tile| rank < tile.rank)
    }

    /// Keeps the picture of `body` on `screen`, unless another thread has found a better one since
    /// [`Self::wants`] was asked.
    pub fn add(
        &self,
        key: FrameKey,
        rank: Rank,
        body: &Body,
        state: u32,
        screen: &Software794x550Renderer,
    ) {
        let size = body.cell.w.max(body.cell.h);
        let scale = (size as usize).div_ceil(TILE.0).max(1) as i32;
        let middle = (body.x + body.cell.w / 2, body.y + body.cell.h / 2);
        let tile = Tile {
            rank,
            state,
            scale,
            picture: Picture::crop(screen, middle, TILE, scale).pack(),
        };
        let mut tiles = self.tiles();
        if tiles.get(&key).is_none_or(|kept| rank < kept.rank) {
            tiles.insert(key, tile);
        }
    }

    /// Frames that something else was drawn over in every picture.
    pub fn covered(&self) -> BTreeSet<FrameKey> {
        let tiles = self.tiles();
        let covered = tiles.iter().filter(|(_, tile)| tile.rank.covered);
        covered.map(|(&key, _)| key).collect()
    }

    /// Contact sheets of the frames of the objects in `files` that are `wanted`, in order.
    pub fn sheets(
        &self,
        title: &str,
        files: &[u32],
        wanted: impl Fn(&FrameKey) -> bool,
    ) -> Vec<Picture> {
        let tiles = self.tiles();
        let mut chosen = Vec::new();
        for &file in files {
            let frames = tiles.range((file, 0)..=(file, u32::MAX));
            for (&(_, frame), tile) in frames.filter(|(key, _)| wanted(key)) {
                let zoom = if tile.scale > 1 {
                    format!("/{}", tile.scale)
                } else {
                    String::new()
                };
                let label = if files.len() > 1 {
                    format!("{file}:{frame}{zoom}")
                } else {
                    format!("{frame} s{}{zoom}", tile.state)
                };
                chosen.push((label, tile.picture.unpack()));
            }
        }
        let pages = chosen.len().div_ceil(COLUMNS * ROWS);
        let page = |(i, tiles): (usize, &[(String, Picture)])| {
            let title = format!("{title} {}/{pages}", i + 1);
            let tiles = tiles
                .iter()
                .map(|(label, tile)| (label.as_str(), tile.clone()));
            contact_sheet(&title, tiles, TILE, COLUMNS)
        };
        chosen
            .chunks(COLUMNS * ROWS)
            .enumerate()
            .map(page)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_render::{Rect, TextureId};

    /// Two threads may both want a frame before either has added it. The better picture stays,
    /// whichever comes first.
    #[test]
    fn a_late_picture_does_not_replace_a_better_one() {
        let screen = Software794x550Renderer::new();
        let body = Body {
            texture: TextureId(0),
            cell: Rect {
                x: 0,
                y: 0,
                w: 79,
                h: 79,
            },
            x: 100,
            y: 100,
            flip: false,
        };
        let key = (1, 0);
        let rank = |covered, number| Rank {
            covered,
            other: false,
            number,
        };
        let (worse, better) = (rank(true, 3), rank(false, 7));
        for order in [[worse, better], [better, worse]] {
            let album = Album::default();
            assert!(order.iter().all(|&rank| album.wants(key, rank, &body)));
            for rank in order {
                album.add(key, rank, &body, 0, &screen);
            }
            assert_eq!(album.tiles()[&key].rank, better);
        }
    }
}
