//! Files that players hand to each other: what is taken, what is refused, and how it is kept.

use lf2_data::encrypt_dat;
use lf2_stream::share::{MAX_FILE_BYTES, MAX_MANIFEST_BYTES, MAX_PIXELS, RECORD_HEAD};
use lf2_stream::{
    check_file, record_head, sha256_hex, Borrowed, BorrowedStore, GuestList, Records, ShareSet,
    SharedFile, SharedManifest, StreamError,
};
use lf2_testkit::synthetic::zstd_frame;
use serde_json::{json, Value};
use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;

/// A bitmap of the given size without compression.
fn bitmap(width: u32, height: i32, bits: u16) -> Vec<u8> {
    let row = (width as usize * usize::from(bits)).div_ceil(32) * 4;
    let mut bmp = vec![0; 54 + row * height.unsigned_abs() as usize];
    bmp[..2].copy_from_slice(b"BM");
    bmp[10] = 54;
    bmp[14] = 40;
    bmp[18..22].copy_from_slice(&width.to_le_bytes());
    bmp[22..26].copy_from_slice(&height.to_le_bytes());
    bmp[26] = 1;
    bmp[28..30].copy_from_slice(&bits.to_le_bytes());
    bmp
}

fn zlib(content: &[u8]) -> Vec<u8> {
    let mut packer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    packer.write_all(content).unwrap();
    packer.finish().unwrap()
}

/// The files of a small edition, as `(path, stored bytes, length of the content, is it packed)`.
fn files() -> Vec<(&'static str, Vec<u8>, usize, bool)> {
    let picture = bitmap(16, 16, 24);
    let sound = [b"DP1\0RIFF" as &[u8], &[0; 400]].concat();
    vec![
        (
            "data/data.txt",
            b"<object>\n<object_end>".to_vec(),
            21,
            false,
        ),
        ("data/a.dat", zstd_frame(&[b'a'; 900]), 900, true),
        ("data/a.wav", zstd_frame(&sound), sound.len(), true),
        ("sprite/a.bmp", zstd_frame(&picture), picture.len(), true),
        // The same content under another name.
        ("sprite/b.bmp", zstd_frame(&picture), picture.len(), true),
        ("bg/arena.dat", zstd_frame(&[b'b'; 700]), 700, true),
    ]
}

/// The name of a file in `cas/`, like `Cas._write` of `tools/build_assets.py` makes it.
fn cas_name(path: &str, bytes: &[u8], packed: bool) -> String {
    let sha256 = sha256_hex(bytes);
    let (_, end) = path.rsplit_once('.').unwrap();
    if packed {
        format!(
            "{}-{}.{end}.zst",
            &sha256_hex(&sha256.clone().into_bytes())[..20],
            &sha256[..8]
        )
    } else {
        format!("{}.{end}", &sha256[..20])
    }
}

fn entry(path: &str, bytes: &[u8], size: usize, packed: bool) -> Value {
    json!({
        "url": format!("cas/{}", cas_name(path, bytes, packed)),
        "size": size,
        "compressedSize": bytes.len(),
        "codec": if packed { "zstd" } else { "raw" },
        "sha256": sha256_hex(bytes),
    })
}

/// The manifest of the edition that [`files`] makes up, with what stays at home.
fn manifest() -> Value {
    let mut listed = serde_json::Map::new();
    for (path, bytes, size, packed) in files() {
        listed.insert(path.into(), entry(path, &bytes, size, packed));
    }
    listed.insert(
        "recording/demo.lfr".into(),
        entry("recording/demo.lfr", b"demo", 4, false),
    );
    json!({
        "edition": "ntsd", "family": "ntsd", "fileCount": listed.len(), "compression": "zstd",
        "bgm": {"bgm/main.wma": "bgm/ntsd/main.mp3"}, "silentBgm": {},
        "characters": [{"id": 1, "name": "Naruto"}], "files": listed,
    })
}

fn guests() -> Value {
    json!({"edition": "ntsd", "family": "ntsd",
        "paths": ["data/data.txt", "data/a.dat", "sprite/a.bmp"]})
}

/// The edition as the one who has it gives it away.
fn own() -> SharedManifest {
    SharedManifest::from_own(manifest().to_string().as_bytes(), "ntsd").unwrap()
}

/// The edition as it arrives.
fn whole() -> Borrowed {
    let manifest = SharedManifest::from_peer(own().to_json().as_bytes(), "ntsd").unwrap();
    let guests = GuestList::read(guests().to_string().as_bytes(), &manifest).unwrap();
    Borrowed {
        manifest,
        guests: Some(guests),
    }
}

fn only_guests() -> Borrowed {
    let whole = whole();
    let guests = whole.guests.unwrap();
    Borrowed {
        manifest: whole.manifest.for_guest(&guests),
        guests: Some(guests),
    }
}

/// A folder that is gone after the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("lf2-borrowed-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }

    /// Everything in it, with `/` between folders.
    fn content(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut folders = vec![self.0.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    folders.push(entry.path());
                } else {
                    let path = entry.path();
                    let path = path.strip_prefix(&self.0).unwrap().to_str().unwrap();
                    found.push(path.replace('\\', "/"));
                }
            }
        }
        found.sort();
        found
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn store_with(folder: &Folder, files_of: &Borrowed) -> BorrowedStore {
    let store = BorrowedStore::new(&folder.0);
    for file in store.missing(files_of.manifest.files()) {
        let all = files();
        let (_, bytes, ..) = all.iter().find(|(path, ..)| *path == file.path).unwrap();
        store.put(file, bytes).unwrap();
    }
    store
}

#[test]
fn files_as_the_asset_builder_packs_them_are_taken() {
    for (path, bytes, size, _) in files() {
        assert_eq!(check_file(path, &bytes, size), Ok(()), "{path}");
    }
    for bits in [8, 16, 24, 32] {
        for height in [-7, 7] {
            let bmp = bitmap(5, height, bits);
            assert_eq!(
                check_file("a.bmp", &bmp, bmp.len()),
                Ok(()),
                "{bits} {height}"
            );
        }
    }
    // `8` and `\x1d` are also how a file of zlib can begin.
    let text = b"8\x1d is no packed file";
    assert_eq!(check_file("a.txt", text, text.len()), Ok(()));
    let packed = zlib(&[b'a'; 5000]);
    assert_eq!(check_file("a.dat", &packed, 5000), Ok(()));
}

#[test]
fn paths_that_an_edition_does_not_have_are_refused() {
    let refused = |path: &str| matches!(check_file(path, b"", 0), Err(StreamError::InvalidPath(_)));
    for path in [
        "",
        "data",
        "data/a",
        "data/a.lua",
        "mods/a.lua",
        "a.lfr",
        "a.mp3",
        "../a.dat",
        "/a.dat",
        "data/../a.dat",
        "data//a.dat",
        "./a.dat",
        "Data/A.dat",
        "data\\a.dat",
        "c:/a.dat",
        "guest/ntsd/data/a.dat",
        "data/a.dat.exe",
        "data/a\0.dat",
    ] {
        assert!(refused(path), "{path:?}");
    }
    // NTSD has one like this.
    assert_eq!(check_file("data/копия data.txt", b"", 0), Ok(()));
}

/// Names of arenas are cut after 29 bytes, which must not be inside of a letter.
#[test]
fn names_that_the_engine_cannot_cut_are_refused() {
    let taken = |text: &str| {
        let plain = text.as_bytes();
        let hidden = encrypt_dat(plain);
        let taken = check_file("bg/a.dat", plain, plain.len()).is_ok();
        let again = check_file("bg/a.dat", &hidden, hidden.len()).is_ok();
        assert_eq!(taken, again, "{text}");
        taken
    };
    // Three bytes each: the cut is after nine and two thirds.
    let (long, short) = ("火".repeat(10), "火".repeat(9));
    let rest = "\r\nwidth: 794 zboundary: 350 470 and so on, so that it looks like a text.";
    assert!(!taken(&format!("name: {long}{rest}{rest}")));
    assert!(!taken(&format!("shadow: name: name: {long}{rest}{rest}")));
    for name in [&short, &format!("ab{long}"), &"a".repeat(60)] {
        assert!(taken(&format!("name: {name}{rest}{rest}")), "{name}");
    }
    assert!(taken(&format!("# {long} name: a{rest}{rest}")));
}

#[test]
fn content_of_another_length_is_refused_before_it_takes_memory() {
    let halted = |path, bytes: &[u8], size| match check_file(path, bytes, size) {
        Err(StreamError::DecompressCapExceeded { read_bytes, .. }) => read_bytes,
        other => panic!("{other:?}"),
    };
    // 400 MB in 12 KB.
    let bomb = zstd_frame(&vec![0; 400 << 20]);
    assert!(bomb.len() < 20_000);
    let claimed = check_file("a.dat", &bomb, 1000);
    assert!(
        matches!(claimed, Err(StreamError::Codec(_))),
        "its window alone is too large"
    );
    assert_eq!(
        halted("a.dat", &bomb, 400 << 20),
        400 << 20,
        "nothing was unpacked"
    );
    let small = zstd_frame(&[0; 5000]);
    assert_eq!(halted("a.dat", &small, 1000), 1001);
    assert_eq!(halted("a.dat", &zlib(&[0; 5000]), 1000), 1001);
    for (bytes, size) in [(&small[..], 5001), (b"text", 3), (b"text", 5), (b"", 1)] {
        let refused = check_file("a.txt", bytes, size);
        assert!(matches!(refused, Err(StreamError::Codec(_))), "{refused:?}");
    }
    let whole = MAX_FILE_BYTES;
    assert_eq!(
        check_file("a.dat", &zstd_frame(&vec![1; whole]), whole),
        Ok(())
    );
    assert_eq!(
        halted("a.dat", &zstd_frame(&vec![1; whole + 1]), whole + 1),
        whole + 1
    );
}

#[test]
fn a_window_larger_than_any_file_is_refused() {
    // No length in the header, and a window of 64 MB instead.
    let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0, (26 - 10) << 3];
    frame.extend([1, 0, 0]);
    let refused = check_file("a.dat", &frame, 0);
    assert_eq!(
        refused,
        Err(StreamError::Codec("zstd window too large".into()))
    );
    frame[5] = (23 - 10) << 3;
    assert_eq!(
        check_file("a.dat", &frame, 0),
        Ok(()),
        "8 MB, as the builder writes it"
    );
    for cut in 4..frame.len() {
        assert!(check_file("a.dat", &frame[..cut], 0).is_err(), "{cut}");
    }
}

#[test]
fn content_that_is_packed_twice_is_refused() {
    let inner = zstd_frame(&[0; 100]);
    for inner in [inner.clone(), zlib(&[0; 100])] {
        let marked = [b"DP1\0", &inner[..]].concat();
        for (path, content) in [("a.dat", &inner), ("a.bmp", &inner), ("a.wav", &marked)] {
            for packed in [zstd_frame(content), zlib(content)] {
                let refused = check_file(path, &packed, content.len());
                assert!(
                    matches!(refused, Err(StreamError::NestedCompression(_))),
                    "{path}"
                );
            }
        }
        // The mark stands for nothing elsewhere.
        assert_eq!(
            check_file("a.dat", &zstd_frame(&marked), marked.len()),
            Ok(())
        );
        assert!(
            check_file("a.wav", &marked, marked.len()).is_err(),
            "not packed on the outside"
        );
    }
}

#[test]
fn pictures_that_are_too_big_or_cut_off_are_refused() {
    let usable = |bmp: &[u8]| match check_file("a.bmp", bmp, bmp.len()) {
        Ok(()) => true,
        Err(StreamError::UnusablePicture(_)) => false,
        other => panic!("{other:?}"),
    };
    let good = bitmap(40, 30, 24);
    assert!(usable(&good));
    assert!(!usable(&good[..good.len() - 1]));
    for cut in 0..54 {
        assert!(!usable(&good[..cut]), "{cut}");
    }
    let with = |at: usize, value: u32| {
        let mut bmp = good.clone();
        bmp[at..at + 4].copy_from_slice(&value.to_le_bytes());
        usable(&bmp)
    };
    assert!(!with(0, 0), "no bitmap");
    assert!(
        !with(10, u32::MAX) && !with(10, 55),
        "pixels behind the end"
    );
    assert!(!with(14, 12) && !with(14, 39), "another header");
    assert!(
        !with(18, 0) && !with(18, u32::MAX) && !with(18, 1 << 31),
        "width"
    );
    assert!(
        !with(22, 0) && !with(22, u32::MAX >> 1) && !with(22, 1 << 31),
        "height"
    );
    assert!(
        !with(28, 1) && !with(28, 4) && !with(28, 48),
        "bits of a pixel"
    );
    assert!(!with(30, 1) && !with(30, 3), "compression");

    // All of these fit into a file. 4000 × 4000 is the most.
    assert!(usable(&bitmap(4000, 4000, 8)));
    assert_eq!(4000 * 4000, MAX_PIXELS);
    assert!(!usable(&bitmap(4000, -4001, 8)));
}

/// Whatever somebody does to a file, checking it ends, and what passes has the promised length.
#[test]
fn damaged_files_never_upset_the_check() {
    let mut state = 0x9e37_79b9_u32;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % below
    };
    let mut others = files();
    // The encoder of `ruzstd` writes compressed blocks, which those above do not have.
    let text: Vec<u8> = (0..4000u32)
        .flat_map(|i| (i * i % 977).to_string().into_bytes())
        .collect();
    others.push((
        "data/b.dat",
        lf2_stream::compress_zstd_pure(&text),
        text.len(),
        true,
    ));
    others.push(("data/c.dat", zlib(&text), text.len(), true));
    let mut passed = 0;
    for (path, bytes, size, _) in others {
        for _ in 0..1500 {
            let mut bytes = bytes.clone();
            for _ in 0..=random(4) {
                let at = random(bytes.len());
                match random(4) {
                    0 => bytes[at] ^= 1 << random(8),
                    1 => bytes[at] = random(256) as u8,
                    2 => bytes.truncate(at + 1),
                    _ => bytes.insert(at, random(256) as u8),
                }
            }
            passed += usize::from(check_file(path, &bytes, size).is_ok());
        }
    }
    assert!(passed > 0, "some damage only changes the content");
}

#[test]
fn a_manifest_loses_what_stays_at_home_and_comes_back_the_same() {
    let own = own();
    let paths: Vec<&str> = own.files().iter().map(|file| &*file.path).collect();
    let all = files();
    let mut expected: Vec<&str> = all.iter().map(|(path, ..)| *path).collect();
    expected.sort_unstable();
    assert_eq!(paths, expected);

    let text = own.to_json();
    let json: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["characters"], manifest()["characters"]);
    assert_eq!(
        (&json["family"], &json["fileCount"]),
        (&json!("ntsd"), &json!(6))
    );
    assert!(json["bgm"].is_null() && json["silentBgm"].is_null());
    let there = SharedManifest::from_peer(text.as_bytes(), "ntsd").unwrap();
    for (theirs, ours) in there.files().iter().zip(own.files()) {
        let (_, kind) = ours.path.rsplit_once('.').unwrap();
        let name = format!("{}.{kind}", ours.sha256);
        assert_eq!(
            *theirs,
            SharedFile {
                name,
                ..ours.clone()
            }
        );
    }
    assert_eq!(there.files().len(), own.files().len());
    // From there on it stays as it is, on the disk or with a third player.
    let again = SharedManifest::from_peer(there.to_json().as_bytes(), "ntsd");
    assert_eq!(again, Ok(there));

    // A page may have been built for files somewhere else.
    let mut moved = manifest();
    for info in moved["files"].as_object_mut().unwrap().values_mut() {
        info["url"] = format!("https://files.example/{}", info["url"].as_str().unwrap()).into();
    }
    let moved = moved.to_string();
    let same = SharedManifest::from_own(moved.as_bytes(), "ntsd").unwrap();
    assert_eq!(same.to_json(), text);
}

/// Otherwise somebody could have their file taken for one of ours with that name.
#[test]
fn a_manifest_does_not_say_what_its_files_are_called_here() {
    let mut json: Value = serde_json::from_str(&own().to_json()).unwrap();
    for url in [
        "cas/0123456789abcdef0123.dat",
        "../../a.dat",
        "",
        "https://files.example/a",
    ] {
        json["files"]["data/a.dat"]["url"] = url.into();
        let taken = SharedManifest::from_peer(json.to_string().as_bytes(), "ntsd");
        assert_eq!(taken, Ok(whole().manifest), "{url}");
    }
    json["files"]["data/a.dat"]["url"] = Value::Null;
    json["files"]["data/a.dat"]["codec"] = "<b>".into();
    let taken = SharedManifest::from_peer(json.to_string().as_bytes(), "ntsd").unwrap();
    assert_eq!(taken.files(), whole().manifest.files());
    assert!(!taken.to_json().contains('<'));
}

#[test]
fn fighters_are_described_with_known_fields_only() {
    let taken = |fighters: Value| {
        let mut json = manifest();
        json["files"]
            .as_object_mut()
            .unwrap()
            .remove("recording/demo.lfr");
        json["characters"] = fighters;
        SharedManifest::from_peer(json.to_string().as_bytes(), "ntsd").is_ok()
    };
    let fighter = json!({
        "id": 7, "name": "Kate", "nameZh": "凯特", "head": "sprite/kate/kate_f.bmp",
        "featured": true, "secret": false,
        "moves": [{"input": "防+前+攻", "condition": "", "skill": "雷电球", "raw": "Zap Ball",
            "frame": 251, "mp": 120, "cost": "气 120", "also": ["防御中"], "note": ""}],
    });
    assert!(taken(json!([fighter])) && taken(json!([])) && taken(json!([{"id": 1}])));
    let long = "a".repeat(1001);
    for (key, value) in [
        ("id", json!("1\" onclick=\"")),
        ("id", json!(1.5)),
        ("id", json!(1u64 << 40)),
        ("name", json!(1)),
        ("name", json!(long)),
        ("head", json!(["a"])),
        ("secret", json!(0)),
        ("moves", json!({})),
        ("moves", json!([{"frame": "1"}])),
        ("moves", json!([{"also": "a"}])),
        ("moves", json!([{"also": [1]}])),
        ("moves", json!([{"html": "a"}])),
        ("html", json!("a")),
    ] {
        let mut changed = fighter.clone();
        changed[key] = value.clone();
        assert!(!taken(json!([changed])), "{key}: {value}");
    }
    assert!(!taken(json!({})) && !taken(json!(["Kate"])) && !taken(Value::Null));
}

#[test]
fn a_manifest_with_anything_wrong_is_refused_as_a_whole() {
    let good: Value = serde_json::from_str(&whole().manifest.to_json()).unwrap();
    let taken = |json: &Value| SharedManifest::from_peer(json.to_string().as_bytes(), "ntsd");
    assert!(taken(&good).is_ok());
    let with = |path: &str, key: &str, value: Value| {
        let mut json = good.clone();
        json["files"][path][key] = value;
        taken(&json).is_ok()
    };
    let (_, bytes, size, _) = &files()[1];
    assert!(!with(
        "data/a.dat",
        "sha256",
        sha256_hex(bytes)[..40].into()
    ));
    assert!(!with("data/a.dat", "size", (-1).into()) && !with("data/a.dat", "size", 1.5.into()));
    assert!(!with("data/a.dat", "size", (MAX_FILE_BYTES + 1).into()));
    assert!(!with(
        "data/a.dat",
        "compressedSize",
        (size + (64 << 10) + 1).into()
    ));
    let sha256 = sha256_hex(bytes);
    for wrong in [sha256.to_uppercase(), sha256.replace(&sha256[..2], "..")] {
        assert!(!with("data/a.dat", "sha256", wrong.into()));
    }
    // The same content cannot have two lengths.
    assert!(!with("sprite/b.bmp", "size", 1.into()));

    let changed = |change: &dyn Fn(&mut Value)| {
        let mut json = good.clone();
        change(&mut json);
        taken(&json).is_ok()
    };
    assert!(!changed(&|json| json["edition"] = "ver3".into()));
    assert!(!changed(&|json| json["family"] = "../ntsd".into()));
    assert!(!changed(&|json| json["files"] = json!({})));
    assert!(!changed(&|json| json["files"] = json!([])));
    for path in [
        "../a.dat",
        "guest/ver3/data/a.dat",
        "data/a.lua",
        "DATA/a.dat",
    ] {
        assert!(
            !changed(&|json| json["files"][path] = json["files"]["data/a.dat"].clone()),
            "{path}"
        );
    }
    for text in ["", "null", "[]", "{}", "{\"edition\":\"ntsd\"}", "\u{0}"] {
        assert!(
            SharedManifest::from_peer(text.as_bytes(), "ntsd").is_err(),
            "{text}"
        );
    }
    let long = [
        good.to_string().into_bytes(),
        vec![b' '; MAX_MANIFEST_BYTES],
    ]
    .concat();
    assert!(SharedManifest::from_peer(&long, "ntsd").is_err());
    assert!(SharedManifest::from_peer(good.to_string().as_bytes(), "../ntsd").is_err());
}

#[test]
fn an_edition_has_limits_as_a_whole() {
    // `count` files with different names, of the given lengths.
    let taken = |count: usize, size: usize, packed: usize| {
        let files = (0..count).map(|i| {
            let sha256 = sha256_hex(&i.to_le_bytes());
            let url = format!("cas/{}-{}.dat.zst", &sha256[..20], &sha256[..8]);
            let info =
                json!({"url": url, "size": size, "compressedSize": packed, "sha256": sha256});
            (format!("data/{i}.dat"), info)
        });
        let files: serde_json::Map<_, _> = files.collect();
        let json = json!({"edition": "ntsd", "family": "ntsd", "files": files});
        SharedManifest::from_peer(json.to_string().as_bytes(), "ntsd").is_ok()
    };
    assert!(taken(4096, 1000, 100) && !taken(4097, 1000, 100));
    // 1 GB of content, and 64 MB to transfer.
    assert!(taken(64, 16 << 20, 1 << 20) && !taken(65, 16 << 20, 1000));
    assert!(!taken(64, 16 << 20, (1 << 20) + 1));
}

#[test]
fn a_list_for_guests_names_only_files_of_its_edition() {
    let whole = whole();
    let read = |json: Value| GuestList::read(json.to_string().as_bytes(), &whole.manifest);
    let list = read(guests()).unwrap();
    assert_eq!(
        list.paths(),
        ["data/data.txt", "data/a.dat", "sprite/a.bmp"],
        "in this order"
    );
    assert_eq!(
        read(serde_json::from_str(&list.to_json()).unwrap()),
        Ok(list.clone())
    );
    let part = whole.manifest.for_guest(&list);
    let paths: Vec<&str> = part.files().iter().map(|file| &*file.path).collect();
    assert_eq!(paths, ["data/a.dat", "data/data.txt", "sprite/a.bmp"]);
    assert_eq!(
        SharedManifest::from_peer(part.to_json().as_bytes(), "ntsd"),
        Ok(part)
    );

    let with = |key: &str, value: Value| {
        let mut json = guests();
        json[key] = value;
        read(json).is_ok()
    };
    assert!(
        !with("paths", json!(["data/data.txt", "data/b.dat"])),
        "there is no such file"
    );
    assert!(!with("paths", json!(["data/data.txt", 1])) && !with("paths", json!("data/data.txt")));
    assert!(
        !with("paths", json!(["data/a.dat"])),
        "nothing says whose data this is"
    );
    assert!(!with("edition", "ver3".into()) && !with("family", "kate".into()));
}

#[test]
fn sets_have_the_names_that_the_relay_uses() {
    for (text, set) in [
        ("ver3", ShareSet::Edition("ver3".into())),
        ("guest:ntsd", ShareSet::Guest("ntsd".into())),
    ] {
        assert_eq!(text.parse(), Ok(set.clone()));
        assert_eq!(set.to_string(), text);
    }
    for text in [
        "",
        "guest:",
        "guest:guest:ntsd",
        "..",
        "a/b",
        "VER3",
        "ver3 ",
        "abcdefghijklmnopq",
    ] {
        assert!(text.parse::<ShareSet>().is_err(), "{text:?}");
    }
}

/// Hands out a few bytes at a time, as a connection does.
struct Trickle<'a>(&'a [u8]);

impl Read for Trickle<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = into.len().min(self.0.len()).min(7);
        into[..count].copy_from_slice(&self.0[..count]);
        self.0 = &self.0[count..];
        Ok(count)
    }
}

#[test]
fn files_come_off_a_stream_one_by_one() {
    let whole = whole();
    let all = files();
    let mut stream = Vec::new();
    let mut ends = vec![0];
    for file in whole.manifest.files() {
        let (_, bytes, ..) = all.iter().find(|(path, ..)| *path == file.path).unwrap();
        let head = record_head(file).unwrap();
        assert_eq!(head[32..], (bytes.len() as u32).to_be_bytes());
        stream.extend(head);
        stream.extend(bytes);
        ends.push(stream.len());
    }
    let mut records = Records::new(Trickle(&stream));
    for file in whole.manifest.files() {
        let (sha256, bytes) = records.next_file().unwrap().unwrap();
        assert_eq!(sha256, file.sha256);
        assert_eq!(file.check(&bytes), Ok(()));
    }
    assert_eq!(records.next_file(), Ok(None));

    // Cut off anywhere but between two files, it says so, and only after the files before that.
    for cut in 0..stream.len() {
        let mut records = Records::new(&stream[..cut]);
        let mut complete = 0;
        let end = loop {
            match records.next_file() {
                Ok(Some(_)) => complete += 1,
                end => break end,
            }
        };
        assert_eq!(
            complete,
            ends.iter().filter(|end| **end <= cut).count() - 1,
            "{cut}"
        );
        assert_eq!(end.is_ok(), ends.contains(&cut), "{cut}");
    }
    let mut endless = [0xff; RECORD_HEAD + 10];
    endless[32..36].copy_from_slice(&u32::MAX.to_be_bytes());
    let refused = Records::new(&endless[..]).next_file();
    assert!(matches!(
        refused,
        Err(StreamError::DecompressCapExceeded { .. })
    ));
}

#[test]
fn an_edition_counts_once_all_of_its_files_are_there() {
    let folder = Folder::new("complete");
    let store = BorrowedStore::new(&folder.0);
    let whole = whole();
    let set = ShareSet::Edition("ntsd".into());
    assert_eq!((store.open(&set), store.sets()), (None, vec![]));
    assert!(!folder.0.exists(), "looking leaves nothing behind");

    let files_there = whole.manifest.files();
    let missing = store.missing(files_there);
    assert_eq!(missing.len(), 5, "two of the six have the same content");
    assert!(store.finish(&set, &whole).is_err());
    let all = files();
    for (file, left) in missing.iter().zip((0..5).rev()) {
        let (_, bytes, ..) = all.iter().find(|(path, ..)| *path == file.path).unwrap();
        // Another file, a damaged one, and one that only the manifest lies about.
        assert!(store.put(file, b"other").is_err());
        assert!(store.put(file, &bytes[1..]).is_err());
        store.put(file, bytes).unwrap();
        store.put(file, bytes).unwrap();
        assert_eq!(store.read(file).as_ref(), Some(bytes));
        assert_eq!(store.missing(files_there).len(), left);
        assert_eq!(store.open(&set), None);
    }
    store.finish(&set, &whole).unwrap();
    assert_eq!(store.open(&set), Some(whole));
    assert_eq!(store.sets(), vec![set.clone()]);
    let content = folder.content();
    assert_eq!(content.len(), 5 + 2, "{content:?}");
    assert!(content.contains(&"manifests/ntsd.json".into()));
    assert!(content.contains(&"guests/ntsd.json".into()));
    // Another run finds the same.
    assert_eq!(BorrowedStore::new(&folder.0).sets(), [set]);
}

#[test]
fn an_edition_stands_in_for_its_guests_but_not_the_other_way_round() {
    let folder = Folder::new("guests");
    let [edition, guest] = ["ntsd", "guest:ntsd"].map(|set| set.parse::<ShareSet>().unwrap());
    let part = only_guests();
    let store = store_with(&folder, &part);
    assert!(
        store.finish(&edition, &whole()).is_err(),
        "the arena is missing"
    );
    assert!(store
        .finish(
            &guest,
            &Borrowed {
                guests: None,
                ..part.clone()
            }
        )
        .is_err());
    store.finish(&guest, &part).unwrap();
    assert_eq!(store.open(&guest), Some(part.clone()));
    assert_eq!(
        (store.open(&edition), store.sets()),
        (None, vec![guest.clone()])
    );

    let store = store_with(&folder, &whole());
    store.finish(&edition, &whole()).unwrap();
    assert_eq!(store.sets(), vec![edition.clone()], "named once");
    fs::remove_dir_all(folder.0.join("guest-only")).unwrap();
    assert_eq!(store.open(&guest), Some(part));
    // Without the list, nobody knows what the guests need.
    store
        .finish(
            &edition,
            &Borrowed {
                guests: None,
                ..whole()
            },
        )
        .unwrap();
    assert_eq!((store.open(&guest), store.sets()), (None, vec![edition]));
}

#[test]
fn damage_is_noticed_and_made_good() {
    let folder = Folder::new("damage");
    let whole = whole();
    let store = store_with(&folder, &whole);
    let set = ShareSet::Edition("ntsd".into());
    store.finish(&set, &whole).unwrap();
    let file = &whole.manifest.files()[0];
    let good = fs::read(store.path_of(file)).unwrap();

    let mut bad = good.clone();
    bad[10] ^= 1;
    fs::write(store.path_of(file), &bad).unwrap();
    assert_eq!(store.read(file), None);
    assert_eq!(store.missing(whole.manifest.files()), [file]);
    store.put(file, &good).unwrap();
    assert_eq!(
        store.missing(whole.manifest.files()),
        [] as [&lf2_stream::SharedFile; 0]
    );

    fs::remove_file(store.path_of(file)).unwrap();
    assert_eq!((store.open(&set), store.sets()), (None, vec![]));
    store.put(file, &good).unwrap();
    for name in ["manifests/ntsd.json", "guests/ntsd.json"] {
        let path = folder.0.join(name);
        let text = fs::read(&path).unwrap();
        fs::write(&path, &text[..text.len() / 2]).unwrap();
        let found = store.open(&set);
        assert_eq!(found.is_some(), name.starts_with("guests"), "{name}");
        assert!(found.is_none_or(|found| found.guests.is_none()));
        fs::write(&path, &text).unwrap();
    }
    assert_eq!(store.open(&set), Some(whole));
    // Files that are none of ours are left alone.
    fs::write(folder.0.join("manifests/..json"), "{}").unwrap();
    fs::write(folder.0.join("manifests/notes.txt"), "").unwrap();
    assert_eq!(store.sets(), [set]);
}

#[test]
fn another_build_of_an_edition_replaces_the_old_one() {
    let folder = Folder::new("replace");
    let set = ShareSet::Edition("ntsd".into());
    let store = store_with(&folder, &whole());
    store.finish(&set, &whole()).unwrap();
    let part = only_guests();
    store
        .finish(&ShareSet::Guest("ntsd".into()), &part)
        .unwrap();

    // The arena and a picture that only one build has are other files now.
    let mut json = manifest();
    let arena = zstd_frame(&[b'c'; 800]);
    json["files"]["bg/arena.dat"] = entry("bg/arena.dat", &arena, 800, true);
    json["files"].as_object_mut().unwrap().remove("data/a.wav");
    (json["files"].as_object_mut().unwrap()).remove("recording/demo.lfr");
    let manifest = SharedManifest::from_peer(json.to_string().as_bytes(), "ntsd").unwrap();
    let new = Borrowed {
        guests: whole().guests,
        manifest,
    };
    let missing = store.missing(new.manifest.files());
    assert_eq!(missing.len(), 1, "the rest is there already");
    store.put(missing[0], &arena).unwrap();
    store.finish(&set, &new).unwrap();
    assert_eq!(store.open(&set), Some(new));
    assert_eq!(store.open(&ShareSet::Guest("ntsd".into())), Some(part));
    let content = folder.content();
    let files = content.iter().filter(|name| name.starts_with("cas/"));
    assert_eq!(files.count(), 4, "{content:?}");
}

/// Every file of every edition passes, and so does its manifest after the way to somebody else.
#[test]
#[ignore = "needs the game data in dist/"]
fn the_real_editions_can_be_handed_over() {
    let dist = lf2_testkit::dist::DistDir::locate();
    for edition in lf2_core::Edition::ALL {
        let name = edition.as_str();
        let text = |folder: &str| fs::read(dist.root().join(folder).join(format!("{name}.json")));
        let manifest = SharedManifest::from_own(&text("manifests").unwrap(), name).unwrap();
        let guests = GuestList::read(&text("guests").unwrap(), &manifest).unwrap();
        let there = SharedManifest::from_peer(manifest.to_json().as_bytes(), name).unwrap();
        // Only the names here are others.
        let (own, same) = (manifest.files(), there.files());
        assert_eq!(own.len(), same.len());
        for (own, file) in own.iter().zip(same) {
            let name = file.name.clone();
            assert_eq!(
                *file,
                SharedFile {
                    name,
                    ..own.clone()
                }
            );
        }
        let again = SharedManifest::from_peer(there.to_json().as_bytes(), name).unwrap();
        assert_eq!(again, there);
        let borrowed = BorrowedStore::new(dist.root());
        let started = std::time::Instant::now();
        for file in manifest.files() {
            let bytes = borrowed
                .read(file)
                .unwrap_or_else(|| panic!("{name}: {}", file.path));
            assert_eq!(file.check(&bytes), Ok(()), "{name}: {}", file.path);
        }
        let (files, part) = (manifest.files().len(), guests.paths().len());
        eprintln!(
            "{name}: {files} files, {part} for guests, {:?}",
            started.elapsed()
        );
    }
}
