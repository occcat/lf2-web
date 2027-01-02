//! Stands in for the part of the relay that passes files on, in tests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use lf2_stream::{ShareSet, Want};
use serde_json::{json, Value};

use crate::lend::{Shelf, Through};
use crate::library::Library;

/// What came to the relay.
#[derive(Clone, Debug, Default)]
pub struct Request {
    /// After `/files`.
    pub path: String,
    /// The pass of a seat, or the name of what is to be given.
    pub key: String,
    pub body: Vec<u8>,
}

impl Request {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }

    /// What somebody wants to have, and of what.
    pub fn want(&self) -> (Want, ShareSet) {
        let asked = self.json();
        let want = match asked["want"].as_str().unwrap() {
            "manifest" => Want::Manifest,
            "guests" => Want::Guests,
            _ => {
                let names = asked["sha"].as_array().unwrap().iter();
                Want::Files(names.map(|sha| sha.as_str().unwrap().to_owned()).collect())
            }
        };
        (want, asked["of"].as_str().unwrap().parse().unwrap())
    }

    pub fn excepts(&self, player: u64) -> bool {
        let asked = self.json();
        asked["except"].as_array().unwrap().contains(&player.into())
    }
}

pub struct Answer {
    pub status: u16,
    pub headers: String,
    pub body: Vec<u8>,
    /// The line breaks after so many bytes of the body.
    pub cut: Option<usize>,
}

impl Answer {
    pub fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            headers: String::new(),
            body: body.to_string().into_bytes(),
            cut: None,
        }
    }

    pub fn given(from: u64, body: Vec<u8>) -> Self {
        Self {
            status: 200,
            headers: format!("X-From: {from}\r\n"),
            body,
            cut: None,
        }
    }
}

/// What the player `from` would answer with the files of `library`.
pub fn give(library: &Library, from: u64, request: &Request) -> Answer {
    let (want, set) = request.want();
    let shelf = Shelf::open(library, &set);
    let content = shelf.map(|shelf| shelf.answer(&want, Through::Relay).content);
    match content.filter(|content| !content.is_empty() && !request.excepts(from)) {
        Some(content) => Answer::given(from, content),
        None => Answer::json(404, json!({"error": "nobody"})),
    }
}

/// Answers everything that comes to `listener` with `answer`, until the test is over.
pub fn serve(listener: TcpListener, answer: impl FnMut(Request) -> Answer + Send + 'static) {
    let answer = Arc::new(Mutex::new(answer));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (stream, answer) = (stream.unwrap(), Arc::clone(&answer));
            std::thread::spawn(move || {
                let mut stream = BufReader::new(stream);
                while let Some(request) = read(&mut stream) {
                    let about = request.path.is_empty();
                    let answer = if about {
                        Answer::json(200, json!({"files": 1, "most": 8 << 20}))
                    } else {
                        answer.lock().unwrap()(request)
                    };
                    if !write(stream.get_mut(), &answer) {
                        return;
                    }
                }
            });
        }
    });
}

fn read(stream: &mut BufReader<TcpStream>) -> Option<Request> {
    let (mut request, mut line, mut length) = (Request::default(), String::new(), 0);
    stream.read_line(&mut line).ok().filter(|read| *read > 0)?;
    let path = line.split(' ').nth(1)?.strip_prefix("/files")?;
    request.path = path.trim_start_matches('/').to_owned();
    loop {
        line.clear();
        stream.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim_end().split_once(": ") else {
            break;
        };
        match name.to_ascii_lowercase().as_str() {
            "authorization" => request.key = value.strip_prefix("Bearer ")?.to_owned(),
            "content-length" => length = value.parse().ok()?,
            _ => {}
        }
    }
    request.body = vec![0; length];
    stream.read_exact(&mut request.body).ok()?;
    Some(request)
}

/// Says whether the line can be used again.
fn write(stream: &mut TcpStream, answer: &Answer) -> bool {
    let (status, length) = (answer.status, answer.body.len());
    let headers = &answer.headers;
    let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {length}\r\n{headers}\r\n");
    let sent = &answer.body[..answer.cut.unwrap_or(length)];
    let written = stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(sent));
    if answer.cut.is_some() {
        let _ = stream.shutdown(Shutdown::Both);
    }
    written.is_ok() && answer.cut.is_none()
}
