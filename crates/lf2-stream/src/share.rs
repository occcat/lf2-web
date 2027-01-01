//! Game files that players hand to each other in an online room: what may be handed over, and what
//! has to be checked about a file before it is kept.
//!
//! Everything that arrives is untrusted, the manifest that says what the files are included. SHA-256
//! only shows that a file is the one of that manifest. So [`check_file`] makes sure that the engine
//! can open it without running out of memory: the engine unpacks whole files and sets no limit.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{self, Read};
use std::str::FromStr;

use lf2_data::{decode_dat_blob, is_zlib, is_zstd};
use serde_json::{json, Map, Value};

use crate::error::StreamError;
use crate::security::{decompress_zlib_capped, decompress_zstd_capped, sanitize_vfs_path};

/// How long one file may be once it is unpacked.
pub const MAX_FILE_BYTES: usize = 16 << 20;
/// How long all files of an edition may be together once they are unpacked.
pub const MAX_TOTAL_BYTES: usize = 1 << 30;
/// How much there may be to transfer for an edition.
pub const MAX_TOTAL_PACKED: usize = 64 << 20;
/// How many files an edition may have.
pub const MAX_FILES: usize = 4096;
/// How long a manifest and a list of the files for guests may be.
pub const MAX_MANIFEST_BYTES: usize = 2 << 20;
/// How many pixels a picture may have.
pub const MAX_PIXELS: usize = 16_000_000;
/// Packing never makes a file longer than this, compared to the content.
const PACKING_MARGIN: usize = 64 << 10;
/// How much of what it has written a Zstandard file may refer back to. Unpacking sets that aside
/// before anything else.
const MAX_WINDOW: u64 = 16 << 20;
/// What the packed sounds begin with.
const DELTA_WAV: &[u8] = b"DP1\0";

/// The kinds of files that are handed over, by the end of their names.
const KINDS: [&str; 4] = ["bmp", "wav", "dat", "txt"];

fn kind_of(path: &str) -> Option<&'static str> {
    let (_, end) = path.rsplit_once('.')?;
    KINDS.into_iter().find(|kind| *kind == end)
}

/// Whether `path` is one that the engine may look for and that an edition may bring along.
fn check_path(path: &str) -> Result<&'static str, StreamError> {
    let wrong = || StreamError::InvalidPath(path.to_owned());
    // `guest/` is where the files of other editions are put.
    if sanitize_vfs_path(path)? != path || path.starts_with("guest/") {
        return Err(wrong());
    }
    kind_of(path).ok_or_else(wrong)
}

/// Whether the engine can open `bytes` as the file `path`, whose content is `size` bytes long
/// according to the manifest. The caller has compared the SHA-256 already.
///
/// # Errors
/// - [`StreamError::InvalidPath`]: nothing under this path may be handed over.
/// - [`StreamError::NestedCompression`]: the content is packed once more.
/// - [`StreamError::UnusablePicture`]: the picture is too big, cut off, or in a format that packing
///   does not write.
/// - Any other: the content cannot be unpacked, has another length, or has a name in it that the
///   engine cannot read.
pub fn check_file(path: &str, bytes: &[u8], size: usize) -> Result<(), StreamError> {
    let kind = check_path(path)?;
    if size > MAX_FILE_BYTES {
        return Err(StreamError::DecompressCapExceeded {
            cap: MAX_FILE_BYTES,
            read_bytes: size,
        });
    }
    let plain = unpack(bytes, size)?;
    if plain.len() != size {
        let len = plain.len();
        let message = format!("{path} holds {len} bytes instead of {size}");
        return Err(StreamError::Codec(message));
    }
    let content = match plain.strip_prefix(DELTA_WAV) {
        Some(rest) if kind == "wav" => rest,
        _ => &plain,
    };
    if is_packed(content) {
        return Err(StreamError::NestedCompression(path.to_owned()));
    }
    if matches!(kind, "dat" | "txt") && !has_usable_names(content, kind == "dat") {
        let message = format!("{path} has a name that cannot be cut");
        return Err(StreamError::Codec(message));
    }
    if kind == "bmp" {
        check_picture(content).ok_or_else(|| StreamError::UnusablePicture(path.to_owned()))?;
    }
    Ok(())
}

/// Unpacks `bytes` the way the engine does, but not beyond `size` bytes.
fn unpack(bytes: &[u8], size: usize) -> Result<Cow<'_, [u8]>, StreamError> {
    if is_zstd(bytes) {
        if zstd_window(bytes).is_none_or(|window| window > MAX_WINDOW) {
            return Err(StreamError::Codec("zstd window too large".into()));
        }
        return decompress_zstd_capped(bytes, size).map(Cow::Owned);
    }
    if is_zlib(bytes) {
        // Any file can begin with these two bytes. The engine takes it as it is then.
        match decompress_zlib_capped(bytes, size) {
            Ok(plain) => return Ok(Cow::Owned(plain)),
            Err(err @ StreamError::DecompressCapExceeded { .. }) => return Err(err),
            Err(_) => {}
        }
    }
    Ok(Cow::Borrowed(bytes))
}

/// How much memory the header of a Zstandard file asks for, see RFC 8878, section 3.1.1.1.
fn zstd_window(bytes: &[u8]) -> Option<u64> {
    let (descriptor, rest) = bytes.get(4..)?.split_first()?;
    if descriptor & 0x20 == 0 {
        let window = *rest.first()?;
        let base = 1u64 << (10 + (window >> 3));
        return Some(base + base / 8 * u64::from(window & 7));
    }
    // The content is unpacked in one piece, and its length is here instead.
    let dictionary = [0, 1, 2, 4][usize::from(descriptor & 3)];
    let length = [1, 2, 4, 8][usize::from(descriptor >> 6)];
    let field = rest.get(dictionary..dictionary + length)?;
    let value = (field.iter().rev()).fold(0u64, |value, byte| value << 8 | u64::from(*byte));
    Some(if length == 2 { value + 256 } else { value })
}

/// Whether the engine would unpack `content` if it were a file.
fn is_packed(content: &[u8]) -> bool {
    let broken = |err| !matches!(err, StreamError::DecompressCapExceeded { .. });
    is_zstd(content)
        || is_zlib(content) && !decompress_zlib_capped(content, MAX_FILE_BYTES).is_err_and(broken)
}

/// The engine cuts the names of arenas after 29 bytes, which ends it in the middle of a letter.
fn has_usable_names(content: &[u8], is_dat: bool) -> bool {
    let Ok(text) = decode_dat_blob(content, is_dat) else {
        return true; // The engine refuses it itself.
    };
    let space = |byte: &u8| matches!(byte, b' ' | b'\t'..=b'\r');
    let mut before: &[u8] = b"";
    (text.split(space).filter(|word| !word.is_empty())).all(|word| {
        let is_name = std::mem::replace(&mut before, word) == b"name:";
        let name = std::str::from_utf8(word).ok().filter(|_| is_name);
        name.is_none_or(|name| name.len() <= 29 || name.is_char_boundary(29))
    })
}

/// Packing turns all pictures into bitmaps without compression. Of those, the file holds every pixel,
/// so that a short file cannot stand for a big picture.
fn check_picture(bmp: &[u8]) -> Option<()> {
    let half = |at: usize| Some(u16::from_le_bytes(bmp.get(at..at + 2)?.try_into().ok()?));
    let word = |at: usize| Some(u32::from_le_bytes(bmp.get(at..at + 4)?.try_into().ok()?));
    // `BITMAPINFOHEADER` or one of its longer versions.
    if !bmp.starts_with(b"BM") || word(14)? < 40 || word(30)? != 0 {
        return None;
    }
    let (start, width, height) = (word(10)?, word(18)?, word(22)? as i32);
    let height = height.unsigned_abs();
    let bits = half(28).filter(|bits| matches!(bits, 8 | 16 | 24 | 32))?;
    let pixels = u64::from(width) * u64::from(height);
    let row = (u64::from(width) * u64::from(bits)).div_ceil(32) * 4;
    let end = u64::from(start).checked_add(row.checked_mul(u64::from(height))?)?;
    (1..=MAX_PIXELS as u64)
        .contains(&pixels)
        .then_some(())
        .filter(|()| end <= bmp.len() as u64)
}

/// What one player can take from another: a whole edition, or that part of it that its fighters need
/// in other editions. Whoever has the edition has the part as well.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ShareSet {
    Edition(String),
    Guest(String),
}

impl ShareSet {
    pub fn edition(&self) -> &str {
        let (Self::Edition(edition) | Self::Guest(edition)) = self;
        edition
    }
}

/// As the relay has it: `ver3` or `guest:ntsd`.
impl fmt::Display for ShareSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Edition(edition) => f.write_str(edition),
            Self::Guest(edition) => write!(f, "guest:{edition}"),
        }
    }
}

impl FromStr for ShareSet {
    type Err = StreamError;

    fn from_str(text: &str) -> Result<Self, StreamError> {
        let (edition, set): (_, fn(String) -> Self) = match text.strip_prefix("guest:") {
            Some(edition) => (edition, Self::Guest),
            None => (text, Self::Edition),
        };
        if is_key(edition) {
            return Ok(set(edition.to_owned()));
        }
        Err(StreamError::Json(format!("no edition: {text:?}")))
    }
}

/// Names of editions and families become part of paths.
fn is_key(text: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    (1..=16).contains(&text.len()) && text.bytes().all(plain)
}

/// One file of an edition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedFile {
    /// Where the engine looks for it.
    pub path: String,
    /// What it is called in `cas/`: for an edition of one's own what the manifest says, and for one
    /// from somebody else its SHA-256. A name that others chose could be that of another file here,
    /// which would then be taken for theirs.
    pub name: String,
    /// Of the bytes as they are stored and transferred.
    pub sha256: String,
    /// How long it is unpacked.
    pub size: usize,
    /// How long it is as it is stored and transferred.
    pub packed: usize,
}

impl SharedFile {
    /// Whether `bytes` are this file, and one that the engine can open.
    pub fn check(&self, bytes: &[u8]) -> Result<(), StreamError> {
        crate::security::verify_sha256(bytes, &self.sha256)?;
        check_file(&self.path, bytes, self.size)
    }

    /// Reads the entry of `path`, which is a file of the given `kind`.
    fn read(path: &str, kind: &str, info: &Value, own: bool) -> Option<Self> {
        let number = |key: &str| usize::try_from(info[key].as_u64()?).ok();
        let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        let sha256 = info["sha256"].as_str()?;
        let name = if own {
            let (_, name) = info["url"].as_str()?.rsplit_once('/')?;
            name.to_owned()
        } else {
            format!("{sha256}.{kind}")
        };
        (sha256.len() == 64 && sha256.bytes().all(hex)).then_some(Self {
            path: path.to_owned(),
            name,
            sha256: sha256.to_owned(),
            size: number("size")?,
            packed: number("compressedSize")?,
        })
    }

    /// The entry of the file in a manifest. Its `codec` is for people only.
    fn entry(&self, codec: &str) -> Value {
        json!({
            "url": format!("cas/{}", self.name),
            "size": self.size,
            "compressedSize": self.packed,
            "codec": codec,
            "sha256": self.sha256,
        })
    }
}

/// What a manifest can say about a fighter, and about one of its moves.
#[derive(Clone, Copy)]
enum Field {
    Flag,
    Number,
    Text,
    Texts,
    Moves,
}

const FIGHTER: &[(&str, Field)] = &[
    ("id", Field::Number),
    ("name", Field::Text),
    ("nameZh", Field::Text),
    ("head", Field::Text),
    ("featured", Field::Flag),
    ("secret", Field::Flag),
    ("moves", Field::Moves),
];
const MOVE: &[(&str, Field)] = &[
    ("input", Field::Text),
    ("condition", Field::Text),
    ("skill", Field::Text),
    ("raw", Field::Text),
    ("note", Field::Text),
    ("cost", Field::Text),
    ("frame", Field::Number),
    ("mp", Field::Number),
    ("also", Field::Texts),
];

impl Field {
    fn holds(self, value: &Value) -> bool {
        match self {
            Self::Flag => value.is_boolean(),
            Self::Number => value.as_i64().is_some_and(|n| i32::try_from(n).is_ok()),
            Self::Text => value.as_str().is_some_and(|text| text.len() <= 1000),
            Self::Texts => (value.as_array())
                .is_some_and(|all| all.len() <= 100 && all.iter().all(|one| Self::Text.holds(one))),
            Self::Moves => described(value, MOVE),
        }
    }
}

/// Whether `list` is one of things that have these fields and no others. Pages show what it says.
fn described(list: &Value, fields: &[(&str, Field)]) -> bool {
    let known = |(name, value): (&String, &Value)| {
        let field = fields.iter().find(|(known, _)| known == name);
        field.is_some_and(|(_, field)| field.holds(value))
    };
    let one = |thing: &Value| (thing.as_object()).is_some_and(|thing| thing.iter().all(known));
    (list.as_array()).is_some_and(|list| list.len() <= 1000 && list.iter().all(one))
}

/// The manifest of an edition, cut down to what can be handed over.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedManifest {
    edition: String,
    /// Everything but the files: `family`, `compression` and `characters`.
    about: Map<String, Value>,
    /// What the manifest says about each file, sorted by path.
    infos: Map<String, Value>,
    files: Vec<SharedFile>,
}

impl SharedManifest {
    /// What can be handed over of `text`, a manifest as `tools/build_assets.py` writes it. Music and
    /// recordings stay where they are.
    pub fn from_own(text: &[u8], edition: &str) -> Result<Self, StreamError> {
        Self::read(text, edition, true)
    }

    /// Reads what another player calls the manifest of `edition`. It is taken as a whole or not at
    /// all, and its files get names of our own, see [`SharedFile::name`].
    pub fn from_peer(text: &[u8], edition: &str) -> Result<Self, StreamError> {
        Self::read(text, edition, false)
    }

    fn read(text: &[u8], edition: &str, own: bool) -> Result<Self, StreamError> {
        let wrong = |what: &str| StreamError::Json(format!("manifest of {edition}: {what}"));
        let json = read_json(text)?;
        let family = json["family"].as_str().filter(|family| is_key(family));
        if !is_key(edition) || json["edition"] != edition || family.is_none() {
            return Err(wrong("it is of another edition"));
        }
        let listed = json["files"].as_object().ok_or_else(|| wrong("no files"))?;
        let (mut infos, mut files) = (Map::new(), Vec::new());
        for (path, info) in listed {
            if own && kind_of(path).is_none() {
                continue;
            }
            let kind = check_path(path)?;
            let file = SharedFile::read(path, kind, info, own);
            let file = file.ok_or_else(|| wrong(&format!("{path} is not described well")))?;
            let codec = info["codec"].as_str().filter(|codec| is_key(codec));
            infos.insert(path.clone(), file.entry(codec.unwrap_or_default()));
            files.push(file);
        }
        let fighters = json.get("characters").cloned().unwrap_or(json!([]));
        if !own && !described(&fighters, FIGHTER) {
            return Err(wrong("the fighters are not described well"));
        }
        let mut about = Map::new();
        about.insert("family".into(), json["family"].clone());
        about.insert("compression".into(), "zstd".into());
        about.insert("characters".into(), fighters);
        let manifest = Self {
            edition: edition.to_owned(),
            about,
            infos,
            files,
        };
        manifest.check_limits().map_err(wrong)?;
        Ok(manifest)
    }

    fn check_limits(&self) -> Result<(), &'static str> {
        if self.files.is_empty() || self.files.len() > MAX_FILES {
            return Err("it has no files or too many");
        }
        let mut names = HashMap::new();
        let (mut total, mut packed) = (0usize, 0usize);
        for file in &self.files {
            if file.size > MAX_FILE_BYTES || file.packed > file.size + PACKING_MARGIN {
                return Err("a file is too long");
            }
            let content = (&file.sha256, file.size, file.packed);
            match names.insert(&file.name, content) {
                None => packed = packed.saturating_add(file.packed),
                Some(other) if other == content => {}
                Some(_) => return Err("two files have the same name"),
            }
            total = total.saturating_add(file.size);
        }
        if total > MAX_TOTAL_BYTES || packed > MAX_TOTAL_PACKED {
            return Err("all files together are too long");
        }
        Ok(())
    }

    pub fn edition(&self) -> &str {
        &self.edition
    }

    /// Sorted by path. Several paths can have the same content, and the same name then.
    pub fn files(&self) -> &[SharedFile] {
        &self.files
    }

    /// The same without the files that `guests` does not name.
    pub fn for_guest(&self, guests: &GuestList) -> Self {
        let named: HashSet<&str> = guests.paths.iter().map(String::as_str).collect();
        let mut part = self.clone();
        part.infos.retain(|path, _| named.contains(path.as_str()));
        part.files.retain(|file| named.contains(file.path.as_str()));
        part
    }

    /// In the form that `tools/build_assets.py` writes.
    pub fn to_json(&self) -> String {
        let sum = |part: fn(&SharedFile) -> usize| self.files.iter().map(part).sum::<usize>();
        let mut json = self.about.clone();
        json.insert("edition".into(), self.edition.clone().into());
        json.insert("fileCount".into(), self.files.len().into());
        json.insert("totalBytes".into(), sum(|file| file.size).into());
        json.insert("compressedBytes".into(), sum(|file| file.packed).into());
        json.insert("files".into(), self.infos.clone().into());
        Value::from(json).to_string()
    }
}

/// Which files of an edition its fighters need in other editions: `guests/<edition>.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestList {
    family: String,
    edition: String,
    paths: Vec<String>,
}

impl GuestList {
    /// Reads the list that belongs to `manifest`. It may only name files that are in there.
    pub fn read(text: &[u8], manifest: &SharedManifest) -> Result<Self, StreamError> {
        let edition = manifest.edition();
        let wrong = |what: &str| StreamError::Json(format!("guests/{edition}.json: {what}"));
        let json = read_json(text)?;
        if json["edition"] != edition || json["family"] != manifest.about["family"] {
            return Err(wrong("it is of another edition"));
        }
        let paths = json["paths"].as_array().ok_or_else(|| wrong("no paths"))?;
        let known: HashSet<&str> = manifest
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        let paths = paths.iter().map(|path| {
            let path = path.as_str().filter(|path| known.contains(path));
            path.map(str::to_owned)
        });
        let paths: Option<Vec<String>> = paths.collect();
        let paths = paths.ok_or_else(|| wrong("it names files that there are not"))?;
        if !paths.iter().any(|path| path == "data/data.txt") || paths.len() > MAX_FILES {
            return Err(wrong("it lacks data/data.txt"));
        }
        Ok(Self {
            family: json["family"].as_str().unwrap_or_default().to_owned(),
            edition: edition.to_owned(),
            paths,
        })
    }

    pub fn paths(&self) -> &[String] {
        &self.paths
    }

    pub fn to_json(&self) -> String {
        let (edition, family) = (&self.edition, &self.family);
        json!({"edition": edition, "family": family, "paths": self.paths}).to_string()
    }
}

fn read_json(text: &[u8]) -> Result<Value, StreamError> {
    if text.len() > MAX_MANIFEST_BYTES {
        return Err(StreamError::Json("too long".into()));
    }
    serde_json::from_slice(text).map_err(|err| StreamError::Json(err.to_string()))
}

/// How long the head of a record is, see [`record_head`].
pub const RECORD_HEAD: usize = 36;

/// Files travel one behind the other, each after a head: the SHA-256 of the bytes that follow, and how
/// many there are, in four bytes with the highest first.
pub fn record_head(file: &SharedFile) -> Result<[u8; RECORD_HEAD], StreamError> {
    let wrong = || StreamError::Codec(format!("{} has no head", file.name));
    let mut head = [0; RECORD_HEAD];
    hex::decode_to_slice(&file.sha256, &mut head[..32]).map_err(|_| wrong())?;
    let length = u32::try_from(file.packed).map_err(|_| wrong())?;
    head[32..].copy_from_slice(&length.to_be_bytes());
    Ok(head)
}

/// Takes files off a stream, in the form that [`record_head`] describes.
pub struct Records<R> {
    from: R,
}

impl<R: Read> Records<R> {
    pub fn new(from: R) -> Self {
        Self { from }
    }

    /// The SHA-256 that the next file is said to have, and its bytes. Nothing was checked yet. There
    /// is `None` after the last one. A stream that ends in between is an error.
    pub fn next_file(&mut self) -> Result<Option<(String, Vec<u8>)>, StreamError> {
        let mut head = [0; RECORD_HEAD];
        let mut have = 0;
        while have < head.len() {
            match self.from.read(&mut head[have..]) {
                Ok(0) if have == 0 => return Ok(None),
                Ok(0) => return Err(StreamError::Http("a file is cut off".into())),
                Ok(more) => have += more,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(StreamError::Http(err.to_string())),
            }
        }
        let (sha256, length) = head.split_at(32);
        let length = length
            .iter()
            .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
        if length > (MAX_FILE_BYTES + PACKING_MARGIN) as u64 {
            return Err(StreamError::DecompressCapExceeded {
                cap: MAX_FILE_BYTES + PACKING_MARGIN,
                read_bytes: length as usize,
            });
        }
        // The length is only a claim, so nothing is set aside for it.
        let mut bytes = Vec::new();
        (self.from.by_ref().take(length).read_to_end(&mut bytes))
            .map_err(|err| StreamError::Http(err.to_string()))?;
        if (bytes.len() as u64) < length {
            return Err(StreamError::Http("a file is cut off".into()));
        }
        Ok(Some((hex::encode(sha256), bytes)))
    }
}
