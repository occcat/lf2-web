//! Files can come from other players. Whatever passes `lf2_stream::check_file` is opened by the
//! engine, which may then refuse it, but must not panic: outside the browser that ends the game.

use lf2_app::Lf2App;
use lf2_audio::{build_pcm_wav, decode_wav, encode_dp1_wav, AudioMixer};
use lf2_core::{Edition, MemoryVfs};
use lf2_data::{decode_dat_blob, encrypt_dat};
use lf2_render::{encode_bmp_24bpp_dims, Lf2Renderer};
use lf2_stream::check_file;
use lf2_testkit::dist::{DistDir, DATA_EXTENSIONS};
use lf2_testkit::synthetic::synthetic_vfs;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// The same numbers in every run.
struct Dice(u32);

impl Dice {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize % end
    }

    /// Changes up to four places of `bytes`.
    fn damage(&mut self, bytes: &mut Vec<u8>) {
        for _ in 0..=self.below(4) {
            if bytes.is_empty() {
                return;
            }
            let at = self.below(bytes.len());
            match self.below(4) {
                0 => bytes[at] ^= 1 << self.below(8),
                1 => bytes[at] = [0, 0x7f, 0x80, 0xff][self.below(4)],
                2 => bytes.truncate(at),
                _ => drop(bytes.splice(at..at, [0xff; 3])),
            }
        }
    }

    /// Changes up to four words of a text as somebody would who looks for trouble.
    fn twist(&mut self, text: &[u8]) -> Vec<u8> {
        const WORDS: [&str; 16] = [
            "-1",
            "0",
            "1",
            "399",
            "400",
            "999",
            "-2147483648",
            "2147483647",
            "99999999999999999999",
            "1e309",
            "nan",
            "-",
            "",
            "<frame>",
            "<bmp_end>",
            "itr:",
        ];
        let mut words: Vec<Vec<u8>> = (text.split(|byte| *byte == b' '))
            .map(<[u8]>::to_vec)
            .collect();
        for _ in 0..=self.below(4) {
            let at = self.below(words.len());
            match self.below(4) {
                0 => drop(words.remove(at)),
                1 => words.truncate(at),
                _ => words[at] = WORDS[self.below(WORDS.len())].into(),
            }
            if words.is_empty() {
                break;
            }
        }
        words.join(&b' ')
    }
}

#[test]
fn damaged_pictures_are_drawn_or_left_out() {
    let mut dice = Dice(0x1234_5678);
    let pixels: Vec<u8> = (0..40 * 30 * 4).map(|i| (i * 7 % 256) as u8).collect();
    let good = encode_bmp_24bpp_dims(40, 30, &pixels).unwrap();
    let (mut taken, mut drawn) = (0, 0);
    for _ in 0..20_000 {
        let mut bmp = good.clone();
        // Most of the file is pixels, where nothing can go wrong.
        let mut head: Vec<u8> = bmp.drain(..54).collect();
        dice.damage(&mut head);
        head.extend(bmp);
        if check_file("sprite/a.bmp", &head, head.len()).is_err() {
            continue;
        }
        taken += 1;
        let mut vfs = MemoryVfs::new();
        vfs.write_file("sprite/a.bmp", head);
        let mut renderer = Lf2Renderer::new();
        for color_key in [false, true] {
            drawn += usize::from(
                renderer
                    .load_texture(&vfs, "sprite/a.bmp", color_key)
                    .is_some(),
            );
            renderer.clear_textures();
        }
        renderer.cache.request_texture(&vfs, "sprite/a.bmp", true);
        renderer.cache.build_requested(&vfs, &mut i64::MAX.clone());
    }
    assert!(taken > 1000 && drawn > 1000, "{taken} {drawn}");
}

#[test]
fn damaged_sounds_are_played_or_left_out() {
    let mut dice = Dice(0x2345_6789);
    let good = build_pcm_wav(1, 22050, 16, 18, &[3; 900], &[(b"LIST", b"INFO")]);
    let (mut taken, mut decoded) = (0, 0);
    for round in 0..20_000 {
        let mut wav = good.clone();
        dice.damage(&mut wav);
        if round % 2 == 0 {
            wav = encode_dp1_wav(&wav);
        }
        if check_file("data/a.wav", &wav, wav.len()).is_err() {
            continue;
        }
        taken += 1;
        let Ok(sample) = decode_wav(&wav) else {
            continue;
        };
        decoded += 1;
        // Played to its end, or for a second if it is slowed down a lot.
        let mut mixer = AudioMixer::new();
        mixer.insert_sample(1, sample);
        mixer.play_sound(1, false, 128, 100, 100);
        let mut heard = [0.0; 2 * 441];
        for _ in 0..100 {
            mixer.mix_f32(&mut heard);
        }
        assert!(heard.iter().all(|sample| sample.is_finite()));
    }
    assert!(taken > 1000 && decoded > 1000, "{taken} {decoded}");
}

/// Loads an edition whose file `path` holds `bytes`. With `play`, its object also fights for a while,
/// going through its frames in no order.
fn open(edition: Edition, vfs: &MemoryVfs, path: &str, bytes: Vec<u8>, play: bool) -> bool {
    let mut dice = Dice(bytes.len() as u32 | 1);
    let mut app = Lf2App::new(edition, false);
    app.vfs = vfs.clone();
    app.vfs.write_file(path, bytes);
    app.set_prewarm_enabled(false);
    app.set_borrowed(true);
    app.startup();
    app.render();
    let Some(db) = app.db.clone().filter(|_| play) else {
        return app.db.is_some();
    };
    // The fighter of the file itself, or one that throws what is in it.
    let object = (db.files.iter()).position(|file| file.source_path.eq_ignore_ascii_case(path));
    let fighter = (db.roster.iter().skip(1)).find(|fighter| {
        let Some((idx, file)) = db.file_by_id(fighter.id) else {
            return false;
        };
        let mut thrown = (0..400).filter_map(|frame| file.frames.get(frame)?.opoint_id());
        Some(idx.as_usize()) == object
            || thrown.any(|id| db.resolve_ref(idx, id).map(|idx| idx.as_usize()) == object)
    });
    let fighter = fighter
        .or(db.roster.get(1))
        .map_or(0, |fighter| fighter.id as i32);
    let opponent = db.roster.last().map_or(0, |fighter| fighter.id as i32);
    app.quick_vs(fighter, opponent, -1);
    for _ in 0..90 {
        app.trigger_p1_frame(
            dice.below(400) as i32,
            if dice.below(2) == 0 { 1 } else { -1 },
        );
        for _ in 0..1 + dice.below(4) {
            app.step_one_tick();
        }
    }
    app.render();
    true
}

/// Runs `rounds` of damage on every data file of an edition and lists those that made a panic.
fn upset(edition: Edition, vfs: &MemoryVfs, rounds: usize, play: bool) -> Vec<String> {
    let mut dice = Dice(0x3456_789a);
    let mut upset = Vec::new();
    let mut opened = 0;
    let files: Vec<(String, Vec<u8>)> = (vfs.iter())
        .filter(|(path, _)| path.ends_with(".dat") || path.ends_with(".txt"))
        .map(|(path, bytes)| (path.to_owned(), bytes.to_vec()))
        .collect();
    for (path, stored) in files {
        let is_dat = path.ends_with(".dat");
        let plain = decode_dat_blob(&stored, is_dat).unwrap();
        for round in 0..rounds {
            let mut bytes = if round % 2 == 0 {
                dice.twist(&plain)
            } else {
                plain.clone()
            };
            if round % 2 == 1 {
                dice.damage(&mut bytes);
            }
            let bytes = if is_dat && round % 4 < 2 {
                encrypt_dat(&bytes)
            } else {
                bytes
            };
            if check_file(&path, &bytes, bytes.len()).is_err() {
                continue;
            }
            let name = format!("{}: {path}, round {round}", edition.as_str());
            match catch_unwind(AssertUnwindSafe(|| open(edition, vfs, &path, bytes, play))) {
                Ok(loaded) => opened += usize::from(loaded),
                Err(_) => upset.push(name),
            }
        }
    }
    assert!(opened > rounds, "{opened}");
    upset
}

/// A match in such an arena would end the game.
#[test]
fn an_arena_without_room_is_refused_unless_it_is_the_players_own() {
    let arena = |width: i32, near: i32, far: i32| {
        let text = format!("name: Here width: {width} zboundary: {near} {far} shadow: s.bmp 30 9");
        let mut vfs = synthetic_vfs();
        let table = vfs.read_file("data/data.txt").unwrap();
        let (table, place) = (String::from_utf8(table.to_vec()).unwrap(), "bg/here/bg.dat");
        let table = format!("{table}\n<background>\nid: 60 file: {place}\n<background_end>\n");
        vfs.write_file("data/data.txt", table.into_bytes());
        vfs.write_file(place, text.into_bytes());
        vfs
    };
    let loads = |vfs: &MemoryVfs, borrowed| {
        let mut app = Lf2App::new(Edition::Vanilla, false);
        app.vfs = vfs.clone();
        app.set_borrowed(borrowed);
        app.startup();
        assert_eq!(app.manifest_loaded, app.load_error.is_none());
        app.manifest_loaded
    };
    for (width, near, far, works) in [
        (794, 350, 470, true),
        (794, 350, 350, true),
        (794, 351, 350, false),
        (20, 350, 470, true),
        (19, 350, 470, false),
        (-1, 350, 470, false),
    ] {
        let vfs = arena(width, near, far);
        assert_eq!(loads(&vfs, true), works, "{width} {near} {far}");
        assert!(loads(&vfs, false));
    }
}

#[test]
fn damaged_data_is_loaded_or_refused() {
    let found = upset(Edition::Vanilla, &synthetic_vfs(), 40, false);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
#[ignore = "needs the game data in dist/"]
fn damaged_data_of_the_real_editions_is_loaded_or_refused() {
    let dist = DistDir::locate();
    let editions = Edition::ALL.into_iter().map(|edition| {
        let vfs = dist.load_vfs(edition, DATA_EXTENSIONS);
        std::thread::spawn(move || upset(edition, &vfs, 2, true))
    });
    let editions: Vec<_> = editions.collect();
    let found = editions
        .into_iter()
        .flat_map(|edition| edition.join().unwrap());
    let found: Vec<String> = found.collect();
    assert!(found.is_empty(), "{found:#?}");
}
