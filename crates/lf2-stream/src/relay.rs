//! Files on their way through the relay of an online room, over HTTP. See `docs/online.md`.
//!
//! Every call waits for the other side, so none of them belongs on the thread that draws.

use std::io::Read;
use std::time::Duration;

use serde_json::{json, Value};
use ureq::http::Response;
use ureq::{Agent, Body};

use crate::share::{Records, ShareSet, MAX_MANIFEST_BYTES};

/// How many files can be asked for at once.
pub const MOST_FILES: usize = 256;
/// What the relay passes on in one answer, unless it says otherwise.
pub const MOST_BYTES: usize = 8 << 20;
/// The relay finds somebody within 50 seconds, or says that it did not.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);
/// The relay gives up on a transfer after ten seconds without a byte.
const STALL: Duration = Duration::from_secs(20);

/// Why the relay had nothing to give.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The seat in the room is gone.
    NoSeat,
    /// Nobody in the room can give it now.
    Nobody,
    /// Too much is going on. It is worth another try after so many seconds.
    Busy(u64),
    /// As much as the relay allows in an hour or a day went through it. So many seconds are left.
    UsedUp(u64),
    /// Whoever was to get the files does not want them any more.
    Gone,
    /// The connection broke, or the other side is no such relay.
    Failed(String),
}

/// What is asked for of a [`ShareSet`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Want {
    /// The manifest, as JSON.
    Manifest,
    /// The list of the files that other editions need, as JSON.
    Guests,
    /// Files by their SHA-256, in the form that [`Records`] reads.
    Files(Vec<String>),
}

impl Want {
    /// What somebody is asked who has `of`.
    pub fn request(&self, of: &ShareSet) -> Value {
        let mut request = match self {
            Self::Manifest => json!({"want": "manifest"}),
            Self::Guests => json!({"want": "guests"}),
            Self::Files(files) => json!({"want": "blobs", "sha": files}),
        };
        request["of"] = of.to_string().into();
        request
    }

    /// Reads a request, which may come from anybody.
    pub fn read(request: &Value) -> Option<(Self, ShareSet)> {
        let want = match request["want"].as_str()? {
            "manifest" => Self::Manifest,
            "guests" => Self::Guests,
            "blobs" => {
                let names = request["sha"].as_array()?;
                let names = names.iter().map(|name| name.as_str().map(str::to_owned));
                Self::Files(names.collect::<Option<_>>()?)
            }
            _ => return None,
        };
        Some((want, request["of"].as_str()?.parse().ok()?))
    }
}

/// An answer that is on its way.
pub struct Answer {
    /// Who gives it, by the `id` of the player in the room.
    pub from: u64,
    pub content: Box<dyn Read>,
}

impl Answer {
    /// The whole answer, which is text.
    pub fn text(self) -> Result<Vec<u8>, Refusal> {
        let mut text = Vec::new();
        let most = MAX_MANIFEST_BYTES as u64 + 1;
        let read = self.content.take(most).read_to_end(&mut text);
        read.map(|_| text).map_err(|err| failed(&err))
    }

    pub fn files(self) -> Records<Box<dyn Read>> {
        Records::new(self.content)
    }
}

/// The relay as the one that passes files on.
#[derive(Clone, Debug)]
pub struct FileRelay {
    agent: Agent,
    url: String,
}

fn failed(err: &dyn std::fmt::Display) -> Refusal {
    Refusal::Failed(err.to_string())
}

impl FileRelay {
    /// `address` is a host and a port.
    pub fn new(address: &str) -> Self {
        let config = Agent::config_builder()
            .http_status_as_error(false)
            // The address is the one that the room itself is at, which no proxy knows about.
            .proxy(None)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_recv_response(Some(ANSWER_WITHIN))
            .timeout_per_read(Some(STALL))
            .timeout_per_write(Some(STALL));
        Self {
            agent: config.build().new_agent(),
            url: format!("http://{address}/files"),
        }
    }

    /// Whether files get through. Says how many bytes one answer can have.
    pub fn probe(&self) -> Result<usize, Refusal> {
        let answer = self.agent.get(&self.url).call();
        let mut answer = succeeded(answer.map_err(|err| failed(&err))?)?;
        let about = read_json(&mut answer)?;
        let most = about["most"].as_u64().filter(|_| about["files"] == 1);
        let most = most.and_then(|most| usize::try_from(most).ok());
        most.ok_or_else(|| Refusal::Failed("it passes no files on".into()))
    }

    fn post(&self, path: &str, key: &str, body: &[u8]) -> Result<Response<Body>, Refusal> {
        let url = format!("{}/{path}", self.url);
        let request = self.agent.post(url);
        let request = request.header("Authorization", format!("Bearer {key}"));
        succeeded(request.send(body).map_err(|err| failed(&err))?)
    }

    /// Asks for something of `of` that somebody else in the room has. `pass` stands for the seat,
    /// and `except` names those who are of no help.
    pub fn want(
        &self,
        pass: &str,
        want: &Want,
        of: &ShareSet,
        except: &[u64],
    ) -> Result<Answer, Refusal> {
        let mut request = want.request(of);
        request["except"] = except.into();
        let answer = self.post("want", pass, request.to_string().as_bytes())?;
        let from = header(&answer, "X-From");
        Ok(Answer {
            from: from.ok_or_else(|| Refusal::Failed("nobody gave this".into()))?,
            content: Box::new(answer.into_body().into_reader()),
        })
    }

    /// What somebody in the room would like to have. `id` is what the relay called it.
    pub fn wanted(&self, id: &str) -> Result<(Want, ShareSet), Refusal> {
        let asked = read_json(&mut self.post("offer", id, b"")?)?;
        Want::read(&asked).ok_or_else(|| failed(&"no idea what is wanted"))
    }

    /// Gives it. Without any `content` the relay asks somebody else. Returns once all of it has
    /// reached the other side.
    pub fn give(&self, id: &str, content: &[u8]) -> Result<(), Refusal> {
        self.post("give", id, content).map(|_| ())
    }
}

/// The value of a header, if it is a number.
fn header(answer: &Response<Body>, name: &str) -> Option<u64> {
    answer.headers().get(name)?.to_str().ok()?.parse().ok()
}

fn read_json(answer: &mut Response<Body>) -> Result<Value, Refusal> {
    let mut text = Vec::new();
    // The longest one names 256 files.
    let reader = answer.body_mut().as_reader();
    let read = reader.take(64 << 10).read_to_end(&mut text);
    read.map_err(|err| failed(&err))?;
    serde_json::from_slice(&text).map_err(|err| failed(&err))
}

fn succeeded(mut answer: Response<Body>) -> Result<Response<Body>, Refusal> {
    let status = answer.status().as_u16();
    if status == 200 {
        return Ok(answer);
    }
    // In case the relay does not say how long to wait.
    let wait = header(&answer, "Retry-After").unwrap_or(5).clamp(1, 86_400);
    let error = read_json(&mut answer).map_or(Value::Null, |json| json["error"].clone());
    Err(match (status, error.as_str()) {
        (401, _) => Refusal::NoSeat,
        (404, Some("nobody")) => Refusal::Nobody,
        (410, _) => Refusal::Gone,
        (429, Some("hour" | "day")) => Refusal::UsedUp(wait),
        (429 | 503, _) => Refusal::Busy(wait),
        (_, error) => Refusal::Failed(format!("{status} {}", error.unwrap_or_default())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// Answers one request after the other, and returns what they were: the first line, the
    /// credentials and the body.
    fn serve(answers: Vec<String>) -> (FileRelay, std::thread::JoinHandle<Vec<[String; 3]>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = FileRelay::new(&listener.local_addr().unwrap().to_string());
        let server = std::thread::spawn(move || {
            let heard = answers.into_iter().map(|answer| {
                let mut stream = BufReader::new(listener.accept().unwrap().0);
                let (mut head, mut line) = (Vec::new(), String::new());
                while stream.read_line(&mut line).unwrap() > 2 {
                    head.push(std::mem::take(&mut line).trim_end().to_owned());
                }
                let find = |name: &str| {
                    let mut lines = head.iter().filter_map(|line| line.split_once(": "));
                    let found = lines.find(|(key, _)| key.eq_ignore_ascii_case(name));
                    found.map(|(_, value)| value.to_owned())
                };
                assert_eq!(find("transfer-encoding"), None, "the relay takes none");
                let length = find("content-length").map_or(0, |length| length.parse().unwrap());
                let mut body = vec![0; length];
                stream.read_exact(&mut body).unwrap();
                stream.get_mut().write_all(answer.as_bytes()).unwrap();
                let key = find("authorization").unwrap_or_default();
                [head[0].clone(), key, String::from_utf8(body).unwrap()]
            });
            heard.collect()
        });
        (relay, server)
    }

    fn answer(status: u16, headers: &str, body: &str) -> String {
        let length = body.len();
        format!(
            "HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {length}\r\n{headers}\r\n{body}"
        )
    }

    #[test]
    fn requests_are_what_the_relay_expects() {
        let asked = r#"{"want":"blobs","of":"guest:ntsd","sha":["ab","cd"]}"#;
        let (relay, server) = serve(vec![
            answer(200, "", r#"{"files":1,"most":1000}"#),
            answer(200, "X-From: 7\r\n", "{}"),
            answer(200, "X-From: 8\r\n", ""),
            answer(200, "", asked),
            answer(200, "", "{}"),
            answer(200, "", "{}"),
        ]);
        let (edition, guest): (ShareSet, ShareSet) =
            ("ver3".parse().unwrap(), "guest:ntsd".parse().unwrap());
        assert_eq!(relay.probe(), Ok(1000));
        let manifest = relay.want("pass", &Want::Manifest, &edition, &[]).unwrap();
        assert_eq!((manifest.from, manifest.text()), (7, Ok(b"{}".to_vec())));
        let files = Want::Files(vec!["ab".into(), "cd".into()]);
        let given = relay.want("pass", &files, &guest, &[2, 3]).unwrap();
        assert_eq!(given.files().next_file(), Ok(None));
        assert_eq!(relay.wanted("id"), Ok((files, guest)));
        assert_eq!(relay.give("id", b"content"), Ok(()));
        assert_eq!(relay.give("id", b""), Ok(()));

        let heard = server.join().unwrap();
        let request = |path: &str, key: &str, body: &str| {
            [
                format!("POST /files/{path} HTTP/1.1"),
                format!("Bearer {key}"),
                body.to_owned(),
            ]
        };
        let get = [
            "GET /files HTTP/1.1".to_owned(),
            String::new(),
            String::new(),
        ];
        assert_eq!(heard[0], get);
        assert_eq!(heard[3], request("offer", "id", ""));
        assert_eq!(heard[4], request("give", "id", "content"));
        assert_eq!(heard[5], request("give", "id", ""));
        for (heard, body) in [
            (
                &heard[1],
                json!({"want": "manifest", "of": "ver3", "except": []}),
            ),
            (
                &heard[2],
                json!({"want": "blobs", "of": "guest:ntsd", "sha": ["ab", "cd"], "except": [2, 3]}),
            ),
        ] {
            let sent: Value = serde_json::from_str(&heard[2]).unwrap();
            assert_eq!(sent, body);
            assert_eq!(heard[..2], request("want", "pass", "")[..2]);
        }
    }

    #[test]
    fn the_player_can_be_told_why_there_is_nothing() {
        let cases = [
            (answer(401, "", r#"{"error":"pass"}"#), Refusal::NoSeat),
            (answer(404, "", r#"{"error":"nobody"}"#), Refusal::Nobody),
            (answer(410, "", r#"{"error":"gone"}"#), Refusal::Gone),
            (
                answer(429, "Retry-After: 2\r\n", r#"{"error":"busy"}"#),
                Refusal::Busy(2),
            ),
            (
                answer(429, "Retry-After: 900\r\n", r#"{"error":"hour"}"#),
                Refusal::UsedUp(900),
            ),
            (answer(503, "", "busy"), Refusal::Busy(5)),
            // Something else answers at this address.
            (answer(404, "", "<html>"), Refusal::Failed("404 ".into())),
            (
                answer(302, "Location: /elsewhere\r\n", ""),
                Refusal::Failed("302 ".into()),
            ),
        ];
        let (answers, refusals): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
        let (relay, server) = serve(answers);
        let set = "ver3".parse().unwrap();
        for refusal in refusals {
            let answer = relay.want("pass", &Want::Manifest, &set, &[]);
            assert_eq!(answer.map(|answer| answer.from), Err(refusal));
        }
        server.join().unwrap();
        // Nobody is there any more.
        assert!(matches!(relay.probe(), Err(Refusal::Failed(_))));
    }
}
