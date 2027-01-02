//! What the two ends of a line tell each other by way of the relay, as in `web/direct.js`: JSON in
//! base64 that is safe in a URL, cut into texts that the relay takes.

use serde_json::{json, Value};

/// The first letter of a text tells how many more belong to it. The relay takes 900 letters at once,
/// and there may be one in front.
const LETTERS: usize = 898;
const TEXTS: usize = 10;
/// The largest whole number that is exact in a browser.
const MOST_TURNS: u64 = (1 << 53) - 1;

#[derive(Clone, Debug, PartialEq)]
pub enum Word {
    Description(String),
    /// An address at which the speaker may be reached.
    Candidate(String),
}

pub fn encode(turn: u64, word: &Word) -> Vec<String> {
    let message = match word {
        Word::Description(sdp) => json!({"turn": turn, "sdp": sdp}),
        Word::Candidate(line) => {
            let candidate = json!({"candidate": line, "sdpMid": null, "sdpMLineIndex": 0});
            json!({"turn": turn, "candidate": candidate})
        }
    };
    let all = encode_base64(message.to_string().as_bytes());
    // Every letter is a byte.
    let texts: Vec<&[u8]> = all.as_bytes().chunks(LETTERS).collect();
    if texts.len() > TEXTS {
        return Vec::new();
    }
    let left = (0..texts.len()).rev();
    let texts = left
        .zip(&texts)
        .map(|(left, text)| format!("{left}{}", String::from_utf8_lossy(text)));
    texts.collect()
}

/// Puts the texts of one speaker together again.
#[derive(Default)]
pub struct Ear {
    /// What has come so far, and how many texts are missing.
    part: Option<(u32, String)>,
}

impl Ear {
    /// What was said and in which turn, once `text` completes it. Some texts may have been lost.
    pub fn hear(&mut self, text: &str) -> Option<(u64, Word)> {
        let mut letters = text.chars();
        let left = letters.next()?.to_digit(10)?;
        let rest = letters.as_str();
        if rest.len() > LETTERS {
            return None;
        }
        let before = self.part.take().filter(|(missing, _)| *missing == left + 1);
        let all = before.map(|(_, before)| before).unwrap_or_default() + rest;
        if left > 0 {
            self.part = Some((left, all));
            return None;
        }
        let message: Value = serde_json::from_slice(&decode_base64(&all)?).ok()?;
        let turn = message["turn"]
            .as_u64()
            .filter(|turn| *turn <= MOST_TURNS)?;
        let word = match (&message["candidate"], &message["sdp"]) {
            (Value::Object(candidate), _) => {
                Word::Candidate(candidate.get("candidate")?.as_str()?.to_owned())
            }
            (_, Value::String(sdp)) => Word::Description(sdp.clone()),
            _ => return None,
        };
        Some((turn, word))
    }
}

fn encode_base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let byte = |i: usize| u32::from(part.get(i).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..=part.len() {
            out.push(LETTERS[(bits >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    out
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|&c| c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(texts: &[String]) -> Option<(u64, Word)> {
        let mut ear = Ear::default();
        let mut last = None;
        for text in texts {
            last = ear.hear(text);
        }
        last
    }

    #[test]
    fn what_is_said_arrives_in_one_piece() {
        for length in [0, 1, 2, 3, 600, 2000, 5000] {
            let word = Word::Description("x".repeat(length));
            let texts = encode(7, &word);
            assert!(texts
                .iter()
                .all(|text| text.len() <= 899 && text.is_ascii()));
            assert!(heard(&texts) == Some((7, word)), "{length}");
        }
        assert_eq!(
            encode(7, &Word::Description("x".repeat(9000))),
            [""; 0],
            "the other side would not take it"
        );
    }

    #[test]
    fn a_browser_says_it_like_this() {
        let said = r#"{"turn":3,"candidate":{"candidate":"candidate:1 1 udp 9 10.0.0.2 5 typ host","sdpMid":"0","sdpMLineIndex":0,"usernameFragment":"Ab"}}"#;
        let text = format!("0{}", encode_base64(said.as_bytes()));
        let line = "candidate:1 1 udp 9 10.0.0.2 5 typ host";
        assert_eq!(
            Ear::default().hear(&text),
            Some((3, Word::Candidate(line.into())))
        );
    }

    #[test]
    fn nonsense_is_not_heard() {
        let text = |said: &str| format!("0{}", encode_base64(said.as_bytes()));
        for text in [
            String::new(),
            "x".into(),
            "0".into(),
            "0*".into(),
            format!("0{}", "A".repeat(899)),
            text("{}"),
            text("[]"),
            text(r#"{"turn":1}"#),
            text(r#"{"turn":1,"sdp":5}"#),
            text(r#"{"turn":1.5,"sdp":"x"}"#),
            text(r#"{"turn":-1,"sdp":"x"}"#),
            text(r#"{"turn":9007199254740992,"sdp":"x"}"#),
            text(r#"{"turn":1,"candidate":{}}"#),
            text(r#"{"turn":1,"candidate":{"candidate":1}}"#),
            "\u{961f}".into(),
        ] {
            assert_eq!(Ear::default().hear(&text), None, "{text}");
        }
        // Of a message in three texts the one in the middle is lost. The next message is fine.
        let long = encode(1, &Word::Description("x".repeat(1800)));
        let [first, _, last] = &long[..] else {
            panic!("{} texts", long.len());
        };
        let mut ear = Ear::default();
        assert_eq!(ear.hear(first), None);
        assert_eq!(ear.hear(last), None);
        let short = Word::Description("y".into());
        assert_eq!(ear.hear(&encode(2, &short)[0]), Some((2, short)));
        // A text that never ends is not kept beyond ten of them.
        for left in (1..10).rev().cycle().take(1000) {
            ear.hear(&format!("{left}{}", "A".repeat(898)));
            assert!(ear.part.as_ref().unwrap().1.len() <= 9 * 898);
        }
    }
}
