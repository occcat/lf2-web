//! `data/data.txt` manifest parser (`0x004122f0`) + built-in Default Arena 99 ("Lee On Road").

use crate::DataError;
use lf2_core::accumulate_token_crc;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ObjectEntry {
    pub id: i32,
    pub obj_type: i32,
    pub file: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BackgroundEntry {
    pub id: i32,
    pub file: String,
}

/// Built-in Default Arena Slot 99 ("Lee On Road") initialized by `0x004122f0`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefaultArenaInfo {
    pub name: String,
    pub random_label: String,
    pub width: i32,
    pub zboundary_min: i32,
    pub zboundary_max: i32,
    pub shadow_w: i32,
    pub shadow_h: i32,
    pub shadow_name: String,
    pub back_layers: [String; 3],
}

impl Default for DefaultArenaInfo {
    fn default() -> Self {
        Self {
            name: "Lee On Road".into(),
            random_label: "Random".into(),
            width: 2400,
            zboundary_min: 350,
            zboundary_max: 470,
            shadow_w: 37,
            shadow_h: 9,
            shadow_name: "shadow1".into(),
            back_layers: ["back99_1".into(), "back99_2".into(), "back99_3".into()],
        }
    }
}

/// Parsed `data/data.txt` manifest with indexed lookups and signed token `data_crc`.
#[derive(Clone, Debug, Default)]
pub struct DataTxt {
    pub objects: Vec<ObjectEntry>,
    pub backgrounds: Vec<BackgroundEntry>,
    pub file_editing: String,
    pub default_arena: DefaultArenaInfo,
    pub data_crc: i32,
    object_index: HashMap<i32, usize>,
    background_index: HashMap<i32, usize>,
}

impl DataTxt {
    /// Parses `data/data.txt` plaintext with 1:1 parity to `0x004122f0` (`data_txt_t::load_from_string`).
    pub fn parse(content: &str, mut inout_crc: Option<&mut i32>) -> Result<Self, DataError> {
        let mut out = Self::default();
        let mut stream = LineStream::new(content);
        let mut saw_section = false;

        while let Some(token) = stream.next_token() {
            if token.starts_with('#') {
                stream.skip_line();
                continue;
            }

            accumulate_token_crc(token.as_bytes(), &mut out.data_crc);
            if let Some(ext) = inout_crc.as_deref_mut() {
                accumulate_token_crc(token.as_bytes(), ext);
            }

            match token {
                "<object>" => {
                    saw_section = true;
                    while let Some(tok) = stream.next_token() {
                        if tok == "<object_end>" {
                            break;
                        }
                        if tok.starts_with('#') {
                            stream.skip_line();
                            continue;
                        }
                        if tok == "id:" {
                            let mut entry = ObjectEntry::default();
                            if let Some(id_tok) = stream.next_token() {
                                entry.id = parse_i32_prefix(id_tok);
                            }
                            while let Some(key) = stream.next_token() {
                                if key.starts_with('#') {
                                    stream.skip_line();
                                    break;
                                }
                                if key == "type:" {
                                    if let Some(v) = stream.next_token() {
                                        entry.obj_type = parse_i32_prefix(v);
                                    }
                                } else if key == "file:" {
                                    if let Some(v) = stream.next_token() {
                                        entry.file = v.to_string();
                                    }
                                    break;
                                } else if key == "<object_end>" {
                                    break;
                                }
                            }
                            out.object_index.insert(entry.id, out.objects.len());
                            out.objects.push(entry);
                        }
                    }
                }
                "<background>" => {
                    saw_section = true;
                    while let Some(tok) = stream.next_token() {
                        if tok == "<background_end>" {
                            break;
                        }
                        if tok.starts_with('#') {
                            stream.skip_line();
                            continue;
                        }
                        if tok == "id:" {
                            let mut entry = BackgroundEntry::default();
                            if let Some(id_tok) = stream.next_token() {
                                entry.id = parse_i32_prefix(id_tok);
                            }
                            while let Some(key) = stream.next_token() {
                                if key.starts_with('#') {
                                    stream.skip_line();
                                    break;
                                }
                                if key == "file:" {
                                    if let Some(v) = stream.next_token() {
                                        entry.file = v.to_string();
                                    }
                                    break;
                                } else if key == "<background_end>" {
                                    break;
                                }
                            }
                            out.background_index.insert(entry.id, out.backgrounds.len());
                            out.backgrounds.push(entry);
                        }
                    }
                }
                "<file_editing>" => {
                    saw_section = true;
                    while let Some(tok) = stream.next_token() {
                        if tok == "<file_editing_end>" {
                            break;
                        }
                        if tok.starts_with('#') {
                            stream.skip_line();
                            continue;
                        }
                        out.file_editing = tok.to_string();
                    }
                }
                _ => {}
            }
        }

        if saw_section || !out.objects.is_empty() || !out.backgrounds.is_empty() {
            Ok(out)
        } else {
            Err(DataError::Parse(
                "data.txt did not contain any valid sections".into(),
            ))
        }
    }

    pub fn find_object(&self, id: i32) -> Option<&ObjectEntry> {
        self.object_index.get(&id).map(|&idx| &self.objects[idx])
    }

    pub fn find_background(&self, id: i32) -> Option<&BackgroundEntry> {
        self.background_index
            .get(&id)
            .map(|&idx| &self.backgrounds[idx])
    }
}

struct LineStream<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> LineStream<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn next_token(&mut self) -> Option<&'a str> {
        while self.pos < self.bytes.len() && is_c_space(self.bytes[self.pos]) {
            self.pos += 1;
        }
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        while self.pos < self.bytes.len() && !is_c_space(self.bytes[self.pos]) {
            self.pos += 1;
        }
        std::str::from_utf8(&self.bytes[start..self.pos]).ok()
    }

    fn skip_line(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
            self.pos += 1;
        }
        if self.pos < self.bytes.len() {
            self.pos += 1;
        }
    }
}

#[inline]
fn is_c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

fn parse_i32_prefix(s: &str) -> i32 {
    let bytes = s.as_bytes();
    let mut i = 0;
    let neg = if bytes.first() == Some(&b'-') {
        i = 1;
        true
    } else if bytes.first() == Some(&b'+') {
        i = 1;
        false
    } else {
        false
    };
    let mut acc = 0u32;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        acc = acc
            .wrapping_mul(10)
            .wrapping_add(u32::from(bytes[i] - b'0'));
        i += 1;
    }
    if neg {
        0u32.wrapping_sub(acc) as i32
    } else {
        acc as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections_comments_crc_and_default_arena() {
        let src = r#"
# Header comment
<object>
id: 11  type: 0  file: data\davis.dat # hero
id: 100 type: 1  file: data\weapon0.dat
<object_end>

<background>
id: 4   file: bg\sys\hkc\bg.dat
<background_end>

<file_editing>
data\davis.txt
<file_editing_end>
"#;
        let mut ext_crc = 0i32;
        let dt = DataTxt::parse(src, Some(&mut ext_crc)).expect("parse data.txt");
        assert_eq!(dt.objects.len(), 2);
        assert_eq!(dt.find_object(11).unwrap().file, r"data\davis.dat");
        assert_eq!(dt.find_object(100).unwrap().obj_type, 1);
        assert_eq!(dt.backgrounds.len(), 1);
        assert_eq!(dt.find_background(4).unwrap().file, r"bg\sys\hkc\bg.dat");
        assert_eq!(dt.file_editing, r"data\davis.txt");
        assert_eq!(dt.data_crc, ext_crc);
        assert_ne!(dt.data_crc, 0);
        assert_eq!(dt.default_arena.name, "Lee On Road");
        assert_eq!(dt.default_arena.width, 2400);
        assert_eq!(dt.default_arena.zboundary_min, 350);
        assert_eq!(dt.default_arena.zboundary_max, 470);
    }
}
