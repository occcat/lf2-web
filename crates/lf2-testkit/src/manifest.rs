//! Reader for the `files` table of `dist/manifests/<edition>.json`.

/// One `files` entry: the path the game uses and the content-addressed blob behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestEntry {
    /// In-game path, for example `data/davis.dat`.
    pub logical_path: String,
    /// Blob path relative to the `dist/` root, for example `cas/<hash>.dat`.
    pub url: String,
}

impl ManifestEntry {
    /// Whether the logical path ends in one of `extensions` (no leading dot, ASCII case ignored).
    pub fn has_extension(&self, extensions: &[&str]) -> bool {
        self.logical_path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| extensions.iter().any(|want| ext.eq_ignore_ascii_case(want)))
    }
}

/// Parsed `files` table of one edition manifest, in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditionManifest {
    pub entries: Vec<ManifestEntry>,
}

impl EditionManifest {
    /// Parses manifest JSON, ignoring every top-level key except `files`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut entries = Vec::new();
        let mut has_files = false;
        let mut json = JsonReader { text, pos: 0 };
        json.object(|json, key| {
            if key != "files" {
                return json.skip_value();
            }
            has_files = true;
            json.object(|json, logical_path| {
                let mut url = None;
                json.object(|json, field| {
                    if field == "url" {
                        url = Some(json.string()?);
                        Ok(())
                    } else {
                        json.skip_value()
                    }
                })?;
                let url = url.ok_or_else(|| format!("`{logical_path}` has no url"))?;
                entries.push(ManifestEntry { logical_path, url });
                Ok(())
            })
        })?;
        if has_files {
            Ok(Self { entries })
        } else {
            Err("missing `files` object".to_string())
        }
    }

    /// Finds an entry by logical path, ignoring ASCII case.
    pub fn find(&self, logical_path: &str) -> Option<&ManifestEntry> {
        self.entries
            .iter()
            .find(|e| e.logical_path.eq_ignore_ascii_case(logical_path))
    }
}

/// Just enough JSON to walk a manifest without adding a dependency to this crate.
struct JsonReader<'a> {
    text: &'a str,
    pos: usize,
}

impl JsonReader<'_> {
    fn error<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at byte {}", self.pos))
    }

    /// Skips whitespace and returns the next byte without consuming it.
    fn peek(&mut self) -> Option<u8> {
        let bytes = self.text.as_bytes();
        while bytes.get(self.pos).is_some_and(u8::is_ascii_whitespace) {
            self.pos += 1;
        }
        bytes.get(self.pos).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.pos += usize::from(found);
        found
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.eat(byte) {
            Ok(())
        } else {
            self.error(&format!("expected `{}`", byte as char))
        }
    }

    /// Reads an object, handing each key to `on_value`, which must consume the value.
    fn object(
        &mut self,
        mut on_value: impl FnMut(&mut Self, String) -> Result<(), String>,
    ) -> Result<(), String> {
        self.expect(b'{')?;
        if self.eat(b'}') {
            return Ok(());
        }
        loop {
            let key = self.string()?;
            self.expect(b':')?;
            on_value(self, key)?;
            if !self.eat(b',') {
                return self.expect(b'}');
            }
        }
    }

    fn skip_value(&mut self) -> Result<(), String> {
        match self.peek() {
            Some(b'{') => self.object(|json, _| json.skip_value()),
            Some(b'[') => {
                self.pos += 1;
                if self.eat(b']') {
                    return Ok(());
                }
                loop {
                    self.skip_value()?;
                    if !self.eat(b',') {
                        return self.expect(b']');
                    }
                }
            }
            Some(b'"') => self.string().map(drop),
            Some(b'-' | b'0'..=b'9' | b't' | b'f' | b'n') => {
                let rest = &self.text[self.pos..];
                self.pos += rest
                    .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '+' | '.'))
                    .unwrap_or(rest.len());
                Ok(())
            }
            _ => self.error("expected a value"),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.pos..];
            let Some(stop) = rest.find(['"', '\\']) else {
                return self.error("unterminated string");
            };
            out.push_str(&rest[..stop]);
            self.pos += stop + 1;
            if rest.as_bytes()[stop] == b'"' {
                return Ok(out);
            }
            let escape = self.text.as_bytes().get(self.pos).copied();
            self.pos += 1;
            out.push(match escape {
                Some(c @ (b'"' | b'\\' | b'/')) => c as char,
                Some(b'b') => '\u{8}',
                Some(b'f') => '\u{c}',
                Some(b'n') => '\n',
                Some(b'r') => '\r',
                Some(b't') => '\t',
                Some(b'u') => self.unicode_escape()?,
                _ => return self.error("invalid escape"),
            });
        }
    }

    /// Decodes the digits after `\u`, including a trailing low surrogate escape.
    fn unicode_escape(&mut self) -> Result<char, String> {
        let first = self.hex4()?;
        let code = if (0xD800..0xDC00).contains(&first) {
            if !self.text[self.pos..].starts_with("\\u") {
                return self.error("unpaired surrogate");
            }
            self.pos += 2;
            let second = self.hex4()?;
            if !(0xDC00..0xE000).contains(&second) {
                return self.error("unpaired surrogate");
            }
            0x1_0000 + ((first - 0xD800) << 10) + (second - 0xDC00)
        } else {
            first
        };
        char::from_u32(code).map_or_else(|| self.error("unpaired surrogate"), Ok)
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let digits = self
            .text
            .get(self.pos..self.pos + 4)
            .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
        match digits.and_then(|d| u32::from_str_radix(d, 16).ok()) {
            Some(value) => {
                self.pos += 4;
                Ok(value)
            }
            None => self.error("invalid unicode escape"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(logical_path: &str, url: &str) -> ManifestEntry {
        ManifestEntry {
            logical_path: logical_path.into(),
            url: url.into(),
        }
    }

    #[test]
    fn parses_only_the_files_table() {
        // `characters` carries a decoy `files` key and a decoy `url`.
        let manifest = EditionManifest::parse(
            r#"{
              "edition": "vanilla", "fileCount": 3, "ratio": -1.5e+3, "silentBgm": null,
              "characters": [{"files": ["x"], "url": "nope"}, [], {}],
              "files": {
                "data/ui/A.BMP": {"url": "cas/1.bmp", "size": 10},
                "data/копия \"x\"\\\u0041\uD83D\uDE00.txt": {"size": 2, "url": "cas\/2.txt"},
                "noext": {"url": "cas/3"}
              },
              "bgm": {}
            }"#,
        )
        .unwrap();
        assert_eq!(
            manifest.entries,
            [
                entry("data/ui/A.BMP", "cas/1.bmp"),
                entry("data/копия \"x\"\\A😀.txt", "cas/2.txt"),
                entry("noext", "cas/3"),
            ]
        );
        assert_eq!(
            manifest.find("DATA/ui/a.bmp"),
            Some(&entry("data/ui/A.BMP", "cas/1.bmp"))
        );
        assert_eq!(manifest.find("data/ui"), None);
        assert!(manifest.entries[0].has_extension(&["dat", "bmp"]));
        assert!(!manifest.entries[0].has_extension(&["dat"]));
        assert!(!manifest.entries[2].has_extension(&["noext"]));
    }

    #[test]
    fn rejects_malformed_manifests() {
        for (text, expected) in [
            ("{}", "missing `files` object"),
            ("", "expected `{` at byte 0"),
            (r#"{"files": {"a": {"size": 1}}}"#, "`a` has no url"),
            (r#"{"files": {"a": {"url": 1}}}"#, "expected `\"`"),
            (r#"{"files": {"a"#, "unterminated string"),
            (r#"{"files": {} "#, "expected `}`"),
            (r#"{"\q": 1}"#, "invalid escape"),
            (r#"{"\uD83Dx": 1}"#, "unpaired surrogate"),
            (r#"{"\u12": 1}"#, "invalid unicode escape"),
            (r#"{"a": }"#, "expected a value"),
        ] {
            let err = EditionManifest::parse(text).unwrap_err();
            assert!(err.contains(expected), "{text}: {err}");
        }
    }
}
