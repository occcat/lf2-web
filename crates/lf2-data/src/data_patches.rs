//! Slips in the NTSD data that make a fighter or an item vanish, show someone else's picture or
//! appear in the wrong place. `docs/original-parity.md` lists each one with its reason.
//!
//! A frame is changed only while it still says what it said when the patch was written, so data that
//! was corrected or exchanged is left alone.

use crate::dat_loader::{FileDef, FrameDef, SparseFrameTable};
use lf2_core::Edition;

/// What to change in a frame, each time from what the data says to what it should say.
#[derive(Clone, Copy, Debug)]
enum Change {
    Picture(u32, u32),
    /// The frame that follows, where the one named does not exist.
    Next(i32, i32),
    /// The frame of the item in the hand.
    HeldItem(u32, u32),
    /// The point of the picture that stands on the ground, where the data forgot it.
    CenterX(i32, i32),
    /// The same point, where all of it belongs to another picture.
    Center((i32, i32), (i32, i32)),
    /// Place and size of the body, and of the obstacle a frozen body is to others.
    Body([i32; 4], [i32; 4]),
    /// The same point for a borrowed picture. The body and the hand stay where they were, so that
    /// nothing but the picture moves. Only for frames without attacks and other points.
    Anchor((i32, i32), (i32, i32)),
}

use Change::{Anchor, Body, Center, CenterX, HeldItem, Next, Picture};

struct Patch {
    object: u32,
    frame: usize,
    changes: &'static [Change],
}

const fn patch(object: u32, frame: usize, changes: &'static [Change]) -> Patch {
    Patch {
        object,
        frame,
        changes,
    }
}

/// As the frame that follows: standing, or falling while in the air.
const IDLE: i32 = 999;

/// Deidara's bird in all its other frames: the point under it, high in the air, and its body.
const BIRD: (i32, i32) = (85, 200);
const BIRD_BODY: [i32; 4] = [42, 15, 115, 125];

const NTSD: [Patch; 29] = [
    // The masked ninja swings a weapon into frame 21, which does not exist. Nobody can see or hit
    // him there until he presses a key. The rest of the swing waits in 22 and 23.
    patch(32, 20, &[Next(21, 22)]),
    patch(32, 23, &[Picture(26, 53)]),
    // Sasori ends both swings of a weapon in the air in frame 53, which does not exist. He is gone
    // until he presses a direction when he hits someone just as he leaves the ground.
    patch(6, 30, &[Next(53, IDLE)]),
    patch(6, 40, &[Next(53, IDLE)]),
    // The transformed Kakuzu throws in the air with pictures beyond the end of his sheet.
    patch(57, 52, &[Picture(97, 67), Anchor((41, 68), (42, 87))]),
    patch(57, 53, &[Picture(98, 68), Anchor((35, 63), (42, 87))]),
    patch(57, 54, &[Picture(99, 69), Anchor((21, 62), (42, 87))]),
    // Pein runs with a heavy item as a white square.
    patch(50, 16, &[Picture(125, 107)]),
    patch(50, 17, &[Picture(126, 108), Anchor((39, 79), (43, 79))]),
    patch(50, 18, &[Picture(127, 109), Anchor((39, 79), (46, 79))]),
    patch(50, 19, &[Picture(128, 118), Anchor((34, 79), (43, 79))]),
    // The masked ninja is gone after throwing a heavy item.
    patch(32, 51, &[Picture(17, 53), Anchor((29, 79), (39, 79))]),
    // The transformed Kakuzu is gone when he attacks with a weapon on the run.
    patch(57, 35, &[Picture(92, 67), Anchor((39, 87), (42, 87))]),
    // Hidan throws a heavy item as scribbles, Kidomaru as Sakon, and Kakuzu turns into Deidara when
    // he stops running with one.
    patch(24, 50, &[Picture(26, 50)]),
    patch(24, 51, &[Picture(35, 52), Anchor((29, 79), (39, 79))]),
    patch(34, 50, &[Picture(26, 51)]),
    patch(34, 51, &[Picture(35, 53), Anchor((29, 79), (39, 79))]),
    patch(25, 19, &[Picture(128, 60), Anchor((34, 79), (39, 79))]),
    // The monsters Kakuzu summons blink out of sight each time they get hit. The frame for it points
    // past the end of their sheets. It takes the picture of the frame after it.
    patch(450, 20, &[Picture(81, 2), Center((39, 79), (67, 45))]),
    patch(451, 20, &[Picture(81, 12), Center((39, 79), (67, 115))]),
    patch(452, 20, &[Picture(81, 12), Center((39, 79), (67, 115))]),
    patch(453, 20, &[Picture(81, 12), Center((39, 79), (67, 115))]),
    // Kisame's water clones rise out of the water and are gone before they stand: the last cell of the
    // sheet is empty. They keep the picture of the frame before.
    patch(17, 329, &[Picture(139, 138)]),
    // The transformed Kakuzu stands beside his shadow while his chakra is drained: the data has the
    // number but not the word `centerx:` in front of it.
    patch(57, 200, &[CenterX(0, 44)]),
    patch(57, 201, &[CenterX(0, 44)]),
    // Neji's weapon blinks while he stands. One frame of four hides it the way his moves do.
    patch(18, 2, &[HeldItem(105, 21)]),
    // A frozen bird sinks into the ground. These frames were copied from a fighter a quarter of its
    // size. With the body of its other frames it can be hit the way it always can, by jumping.
    patch(
        58,
        200,
        &[Center((39, 79), BIRD), Body([10, 9, 55, 68], BIRD_BODY)],
    ),
    patch(
        58,
        201,
        &[Center((39, 79), BIRD), Body([8, 6, 67, 73], BIRD_BODY)],
    ),
    patch(
        58,
        202,
        &[Center((39, 79), BIRD), Body([8, 6, 67, 73], BIRD_BODY)],
    ),
];

/// Lee holds light weapons in frame 36, turned backwards. The explosive tag alone has none and is
/// invisible in his hand. It takes the pose of the other weapons.
const TAG: u32 = 100;
const TAG_HELD: usize = 35;
const TAG_HELD_BACKWARDS: usize = 36;
const TAG_PICTURE: Change = Picture(35, 14);

/// `itr` kind of a body that others cannot walk through.
const OBSTACLE: u32 = 14;

/// Corrects what the data gets wrong. Runs after everything else that changes frames.
pub fn correct_pictures(edition: Edition, file: &mut FileDef) {
    if edition != Edition::Ntsd {
        return;
    }
    for patch in NTSD.iter().filter(|patch| patch.object == file.original_id) {
        let frames = &mut file.frames;
        let still_wrong = frames
            .get(patch.frame)
            .is_some_and(|frame| patch.changes.iter().all(|c| c.applies(frame, frames)));
        if still_wrong {
            for change in patch.changes {
                change.apply(patch.frame, frames);
            }
        }
    }
    if file.original_id == TAG && !file.frames.is_present(TAG_HELD_BACKWARDS as i32) {
        let frames = &mut file.frames;
        let held = frames.get(TAG_HELD).cloned();
        if let Some(held) = held.filter(|held| TAG_PICTURE.applies(held, frames)) {
            let (itrs, bdys) = (held.itrs(frames).to_vec(), held.bdys(frames).to_vec());
            frames.upsert_frame(TAG_HELD_BACKWARDS, held, &itrs, &bdys);
            TAG_PICTURE.apply(TAG_HELD_BACKWARDS, frames);
        }
    }
}

impl Change {
    fn applies(self, frame: &FrameDef, frames: &SparseFrameTable) -> bool {
        match self {
            Picture(from, _) => frame.pic == from,
            Next(from, to) => {
                let leads_on = to == IDLE || frames.is_present(to);
                frame.next == from && !frames.is_present(from) && leads_on
            }
            HeldItem(from, _) => frame.wpoint.weaponact == from,
            CenterX(from, _) => frame.centerx == from,
            Center(from, _) => (frame.centerx, frame.centery) == from,
            Body(from, _) => {
                let bdys = frame.bdys(frames);
                let itrs = frame.itrs(frames);
                !bdys.is_empty()
                    && bdys.iter().all(|b| [b.x, b.y, b.w, b.h] == from)
                    && itrs
                        .iter()
                        .all(|i| i.kind == OBSTACLE && [i.x, i.y, i.w, i.h] == from)
            }
            Anchor(from, _) => {
                (frame.centerx, frame.centery) == from
                    && frame.itr_range.is_empty()
                    && (frame.opoint.kind, frame.cpoint.kind, frame.bpoint.x) == (0, 0, 0)
            }
        }
    }

    fn apply(self, id: usize, frames: &mut SparseFrameTable) {
        let Some(frame) = frames.get_mut(id) else {
            return;
        };
        match self {
            Picture(_, to) => frame.pic = to,
            Next(_, to) => frame.next = to,
            HeldItem(_, to) => frame.wpoint.weaponact = to,
            CenterX(_, to) => frame.centerx = to,
            Center(_, to) => (frame.centerx, frame.centery) = to,
            Body(_, to) => {
                let bdys = frame.bdy_range.start as usize..frame.bdy_range.end as usize;
                let itrs = frame.itr_range.start as usize..frame.itr_range.end as usize;
                for bdy in &mut frames.bdys[bdys] {
                    [bdy.x, bdy.y, bdy.w, bdy.h] = to;
                }
                for itr in &mut frames.itrs[itrs] {
                    [itr.x, itr.y, itr.w, itr.h] = to;
                }
            }
            Anchor(from, to) => {
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                (frame.centerx, frame.centery) = to;
                frame.wpoint.x += dx;
                frame.wpoint.y += dy;
                let bdys = frame.bdy_range.start as usize..frame.bdy_range.end as usize;
                for bdy in &mut frames.bdys[bdys] {
                    bdy.x += dx;
                    bdy.y += dy;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dat_loader::{parse_dat_content, Bdy, Itr, Wpoint};

    /// The object as the data has it: the frames of its patches, still with what is wrong.
    fn as_shipped(object: u32) -> FileDef {
        let mut file = parse_dat_content(b"<bmp_begin>\n<bmp_end>\n", object, 0);
        for patch in NTSD.iter().filter(|patch| patch.object == object) {
            let mut frame = FrameDef {
                wpoint: Wpoint {
                    kind: 1,
                    x: 40,
                    y: 50,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut body = [10, 20, 30, 60];
            for change in patch.changes {
                match *change {
                    Picture(from, _) => frame.pic = from,
                    Next(from, to) => {
                        frame.next = from;
                        if to != IDLE && !file.frames.is_present(to) {
                            add(&mut file, to as usize, FrameDef::default());
                        }
                    }
                    HeldItem(from, _) => frame.wpoint.weaponact = from,
                    CenterX(from, _) => frame.centerx = from,
                    Center(from, _) | Anchor(from, _) => (frame.centerx, frame.centery) = from,
                    Body(from, _) => body = from,
                }
            }
            add_with_body(&mut file, patch.frame, frame, body);
        }
        file
    }

    fn add(file: &mut FileDef, id: usize, frame: FrameDef) {
        add_with_body(file, id, frame, [10, 20, 30, 60]);
    }

    fn add_with_body(file: &mut FileDef, id: usize, frame: FrameDef, body: [i32; 4]) {
        let [x, y, w, h] = body;
        let kind = 0;
        file.frames
            .upsert_frame(id, frame, &[], &[Bdy { kind, x, y, w, h }]);
    }

    fn first_body(file: &FileDef, id: usize) -> [i32; 4] {
        let body = &file.frames.bdys(id)[0];
        [body.x, body.y, body.w, body.h]
    }

    fn corrected(mut file: FileDef) -> FileDef {
        correct_pictures(Edition::Ntsd, &mut file);
        file
    }

    /// Where the body and the hand are in the world, seen from the fighter.
    fn reach(file: &FileDef, id: usize) -> [i32; 4] {
        let frame = file.frames.get(id).unwrap();
        let body = &file.frames.bdys(id)[0];
        [
            body.x - frame.centerx,
            body.y - frame.centery,
            frame.wpoint.x - frame.centerx,
            frame.wpoint.y - frame.centery,
        ]
    }

    #[test]
    fn every_patch_takes_effect() {
        for patch in &NTSD {
            let (object, id) = (patch.object, patch.frame);
            let before = as_shipped(object);
            let after = corrected(before.clone());
            let frame = after.frames.get(id).unwrap();
            for change in patch.changes {
                let done = match *change {
                    Picture(_, to) => frame.pic == to,
                    Next(_, to) => frame.next == to,
                    HeldItem(_, to) => frame.wpoint.weaponact == to,
                    CenterX(_, to) => frame.centerx == to,
                    Center(_, to) => (frame.centerx, frame.centery) == to,
                    Body(_, to) => first_body(&after, id) == to,
                    Anchor(_, to) => {
                        assert_eq!(reach(&after, id), reach(&before, id), "{object}:{id}");
                        (frame.centerx, frame.centery) == to
                    }
                };
                assert!(done, "{object}:{id} {change:?}");
            }
            // Once corrected, a second pass finds nothing to do.
            assert_eq!(corrected(after.clone()), after, "{object}");
        }
    }

    #[test]
    fn a_patch_leaves_other_values_alone() {
        for patch in &NTSD {
            let (object, id) = (patch.object, patch.frame);
            for change in patch.changes {
                let mut file = as_shipped(object);
                let first = file.frames.get(id).unwrap().bdy_range.start as usize;
                file.frames.bdys[first].w += i32::from(matches!(change, Body(..)));
                let frame = file.frames.get_mut(id).unwrap();
                match change {
                    Body(..) => {}
                    Picture(..) => frame.pic += 1000,
                    Next(..) => frame.next = 1,
                    HeldItem(..) => frame.wpoint.weaponact = 35,
                    CenterX(..) => frame.centerx = 40,
                    Center(..) | Anchor(..) => frame.centery -= 1,
                }
                let before = (frame.clone(), file.frames.bdys(id).to_vec());
                let file = corrected(file);
                let after = file.frames.get(id).unwrap().clone();
                let after = (after, file.frames.bdys(id).to_vec());
                assert_eq!(after, before, "{object}:{id} {change:?}");
            }
        }
    }

    #[test]
    fn a_patch_belongs_to_one_object_of_one_edition() {
        for patch in &NTSD {
            let shipped = as_shipped(patch.object);
            for edition in Edition::ALL.into_iter().filter(|e| *e != Edition::Ntsd) {
                let mut file = shipped.clone();
                correct_pictures(edition, &mut file);
                assert_eq!(file, shipped, "{edition:?}");
            }
            let mut other = shipped;
            (other.id, other.original_id) = (9999, 9999);
            assert_eq!(corrected(other.clone()), other);
        }
    }

    #[test]
    fn a_defined_follow_up_is_kept() {
        let mut file = as_shipped(32);
        add(&mut file, 21, FrameDef::default());
        assert_eq!(corrected(file).frames.get(20).unwrap().next, 21);
        let mut file = as_shipped(6);
        add(&mut file, 53, FrameDef::default());
        assert_eq!(corrected(file).frames.get(30).unwrap().next, 53);

        // The rest of the swing is missing.
        let mut file = parse_dat_content(b"<bmp_begin>\n<bmp_end>\n", 32, 0);
        let swing = FrameDef {
            next: 21,
            ..Default::default()
        };
        add(&mut file, 20, swing);
        assert_eq!(corrected(file).frames.get(20).unwrap().next, 21);
    }

    #[test]
    fn a_frame_with_an_attack_is_not_moved() {
        let mut file = as_shipped(57);
        let frame = file.frames.get(54).unwrap().clone();
        file.frames
            .upsert_frame(54, frame, &[Itr::default()], &[Bdy::default()]);
        assert_eq!(corrected(file).frames.get(54).unwrap().pic, 99);
    }

    #[test]
    fn a_frozen_bird_is_an_obstacle_where_its_body_is() {
        let frozen = |kind| {
            let mut file = as_shipped(58);
            let frame = file.frames.get(201).unwrap().clone();
            let body = file.frames.bdys(201).to_vec();
            let [x, y, w, h] = [8, 6, 67, 73];
            let obstacle = Itr {
                kind,
                x,
                y,
                w,
                h,
                ..Default::default()
            };
            file.frames.upsert_frame(201, frame, &[obstacle], &body);
            corrected(file)
        };
        let file = frozen(OBSTACLE);
        let itr = &file.frames.itrs(201)[0];
        assert_eq!([itr.x, itr.y, itr.w, itr.h], BIRD_BODY);
        assert_eq!(first_body(&file, 201), BIRD_BODY);

        // Anything else in that place is not what the patch knows.
        let file = frozen(0);
        assert_eq!(first_body(&file, 201), [8, 6, 67, 73]);
        assert_eq!(file.frames.get(201).unwrap().centery, 79);
    }

    #[test]
    fn the_tag_gets_the_pose_it_lacks() {
        let tag = |pic| {
            let mut file = parse_dat_content(b"<bmp_begin>\n<bmp_end>\n", TAG, 1);
            let held = FrameDef {
                pic,
                state: 1001,
                centerx: 24,
                ..Default::default()
            };
            add(&mut file, TAG_HELD, held);
            file
        };
        let file = corrected(tag(35));
        let (held, backwards) = (file.frames.get(35).unwrap(), file.frames.get(36).unwrap());
        assert_eq!((held.pic, backwards.pic), (35, 14));
        assert_eq!((backwards.state, backwards.centerx), (1001, 24));
        assert_eq!(backwards.frame_id, 36);
        assert_eq!(file.frames.bdys(36), file.frames.bdys(35));

        // Another picture, or a pose of its own.
        assert!(!corrected(tag(34)).frames.is_present(36));
        let mut file = tag(35);
        add(&mut file, 36, FrameDef::default());
        assert_eq!(corrected(file).frames.get(36).unwrap().pic, 0);
    }
}
