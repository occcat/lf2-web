//! Writes the port's parsed game data the way the original engine lays it out in memory.
//!
//! Both sides of the comparison then start from the same numbers, so a difference can only come
//! from the battle loop, never from reading a `.dat` file.

use lf2_core::prng::RANDOM_TABLE;
use lf2_data::{AssetDb, Bdy, FileDef, FrameDef, Itr};

const FILE_SIZE: usize = 0x25360;
const FRAMES: usize = 0x7a4;
const FRAME_SIZE: usize = 0x178;

/// `LF2I`, object count, arena width and depth, random table, then for each object the size of its
/// box pool, its record and the pool. Box pointers are offsets into the pool.
pub fn write(db: &AssetDb, (width, z_min, z_max): (i32, i32, i32)) -> Vec<u8> {
    let mut out = b"LF2I".to_vec();
    out.extend((db.files.len() as u32).to_le_bytes());
    for bound in [width, z_min, z_max] {
        out.extend(bound.to_le_bytes());
    }
    out.extend(RANDOM_TABLE);
    for file in &db.files {
        let (record, pool) = object(file);
        out.extend((pool.len() as u32).to_le_bytes());
        out.extend(record);
        out.extend(pool);
    }
    out
}

struct Record(Vec<u8>);

impl Record {
    fn put(&mut self, at: usize, value: i32) {
        self.0[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_all(&mut self, at: usize, values: &[i32]) {
        for (i, value) in values.iter().enumerate() {
            self.put(at + 4 * i, *value);
        }
    }

    fn put_f64(&mut self, at: usize, value: f64) {
        self.0[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
}

fn object(file: &FileDef) -> (Vec<u8>, Vec<u8>) {
    let mut r = Record(vec![0; FILE_SIZE]);
    let mut pool = Vec::new();
    r.put(0x00, file.walking_frame_rate as i32);
    r.put(0x18, file.running_frame_rate as i32);
    let speeds = [
        (0x08, file.walking_speed),
        (0x10, file.walking_speedz),
        (0x20, file.running_speed),
        (0x28, file.running_speedz),
        (0x30, file.heavy_walking_speed),
        (0x38, file.heavy_walking_speedz),
        (0x40, file.heavy_running_speed),
        (0x48, file.heavy_running_speedz),
        (0x50, file.jump_height),
        (0x58, file.jump_distance),
        (0x60, file.jump_distancez),
        (0x68, file.dash_height),
        (0x70, file.dash_distance),
        (0x78, file.dash_distancez),
        (0x80, file.rowing_height),
        (0x88, file.rowing_distance),
    ];
    for (at, speed) in speeds {
        r.put_f64(at, speed);
    }
    r.put_all(0x90, &[file.weapon_hp, file.weapon_drop_hurt]);
    r.put_all(
        0xa4,
        &[
            file.weapon_hit_sound_id,
            file.weapon_drop_sound_id,
            file.weapon_broken_sound_id,
        ],
    );
    for (i, strength) in file.attacking_itrs.iter().enumerate() {
        r.put_all(0xb0 + 0x50 * i, &itr(strength));
    }
    r.put_all(0x6f4, &[file.id as i32, file.obj_type as i32]);
    for id in 0..400 {
        let at = FRAMES + FRAME_SIZE * id;
        // An undefined frame is what the original's frame constructor leaves behind.
        frame(
            &mut r,
            &mut pool,
            at,
            file,
            file.frames.get_or_blank(id).unwrap(),
        );
        r.put(at, i32::from(file.frames.is_present(id as i32)));
    }
    (r.0, pool)
}

fn frame(r: &mut Record, pool: &mut Vec<u8>, at: usize, file: &FileDef, f: &FrameDef) {
    r.put_all(
        at + 0x04,
        &[
            f.pic as i32,
            f.state as i32,
            f.wait as i32,
            f.next,
            f.dvx,
            f.dvy,
            f.dvz,
        ],
    );
    let commands = [
        f.hit_a, f.hit_d, f.hit_j, f.hit_fa, f.hit_ua, f.hit_da, f.hit_fj, f.hit_uj, f.hit_dj,
        f.hit_ja,
    ];
    r.put_all(at + 0x24, &commands.map(|c| c as i32));
    r.put_all(at + 0x4c, &[f.mp, f.centerx, f.centery]);
    let o = &f.opoint;
    r.put_all(
        at + 0x58,
        &[
            o.kind as i32,
            o.x,
            o.y,
            o.action as i32,
            o.dvx,
            o.dvy,
            o.oid as i32,
            o.facing,
        ],
    );
    r.put_all(at + 0x7c, &[f.bpoint.x, f.bpoint.y]);
    let c = &f.cpoint;
    // The original has no marker for a grab that does not throw: it leaves zero.
    let throwvx = if c.is_unthrown() { 0 } else { c.throwvx };
    r.put_all(
        at + 0x88,
        &[
            c.kind,
            c.x,
            c.y,
            c.injury_or_front,
            c.cover_or_back,
            c.vaction,
            c.aaction,
            c.jaction,
            c.daction,
            throwvx,
            c.throwvy,
            c.hurtable,
            c.decrease,
            c.dircontrol,
            c.taction,
            c.throwinjury,
            c.throwvz,
        ],
    );
    let w = &f.wpoint;
    r.put_all(
        at + 0xd8,
        &[
            w.kind as i32,
            w.x,
            w.y,
            w.weaponact as i32,
            w.attacking as i32,
            w.cover as i32,
            w.dvx,
            w.dvy,
            w.dvz,
        ],
    );
    r.put(at + 0x174, f.sound_id);

    let itrs = &file.frames.itrs[f.itr_range.start as usize..f.itr_range.end as usize];
    let bdys = &file.frames.bdys[f.bdy_range.start as usize..f.bdy_range.end as usize];
    boxes(r, pool, at, [0x128, 0x130, 0x138], itrs, |i| {
        (itr(i).to_vec(), [i.x, i.y, i.w, i.h])
    });
    boxes(r, pool, at, [0x12c, 0x134, 0x148], bdys, |b| {
        (bdy(b).to_vec(), [b.x, b.y, b.w, b.h])
    });
}

/// Appends boxes to the pool and stores their count, their pointer and the box around them all.
fn boxes<T>(
    r: &mut Record,
    pool: &mut Vec<u8>,
    at: usize,
    [count, pointer, around]: [usize; 3],
    list: &[T],
    encode: impl Fn(&T) -> (Vec<i32>, [i32; 4]),
) {
    if list.is_empty() {
        return;
    }
    r.put(at + count, list.len() as i32);
    r.put(at + pointer, pool.len() as i32);
    let mut edge = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for item in list {
        let (fields, [x, y, w, h]) = encode(item);
        pool.extend(fields.iter().flat_map(|v| v.to_le_bytes()));
        edge = [
            edge[0].min(x),
            edge[1].min(y),
            edge[2].max(x + w),
            edge[3].max(y + h),
        ];
    }
    r.put_all(
        at + around,
        &[edge[0], edge[1], edge[2] - edge[0], edge[3] - edge[1]],
    );
}

fn itr(i: &Itr) -> [i32; 20] {
    [
        i.kind as i32,
        i.x,
        i.y,
        i.w,
        i.h,
        i.dvx,
        i.dvy,
        i.fall,
        i.arest as i32,
        i.vrest as i32,
        i.respond as i32,
        i.effect as i32,
        i.catching_act_1 as i32,
        i.catching_act_2 as i32,
        i.caught_act_1 as i32,
        i.caught_act_2 as i32,
        i.bdefend as i32,
        i.injury,
        i.zwidth as i32,
        0,
    ]
}

fn bdy(b: &Bdy) -> [i32; 10] {
    [b.kind as i32, b.x, b.y, b.w, b.h, 0, 0, 0, 0, 0]
}
