//! A Discord on this computer, for tests: it gets the requests Trix makes and
//! answers whatever the test wants, as slowly and as badly as the test wants.

// Each test program uses another part of it.
#![allow(dead_code)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const ID: &str = "1184561234567890123";
pub const TOKEN: &str = "aB3-_dEfGhIjKlMnOpQrStUvWxYz0123456789aB3-_dEfGhIjKlMnOpQrStUvWxYz01";

pub fn address() -> String {
    format!("https://discord.com/api/webhooks/{ID}/{TOKEN}")
}

/// One request as it came in.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    pub method: String,
    /// Behind `/api/v10`, with what follows `?`.
    pub path: String,
    /// Names in small letters.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Asked {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    /// The JSON that came with a clip.
    pub fn message(&self) -> serde_json::Value {
        let parts = self.parts();
        serde_json::from_slice(&parts.iter().find(|(name, _)| name == "payload_json").unwrap().1)
            .unwrap()
    }

    /// The file that came with it, and what it is called.
    pub fn file(&self) -> (String, Vec<u8>) {
        let mut parts = self.parts();
        let at = parts.iter().position(|(name, _)| name.starts_with("files[0]:")).unwrap();
        let (name, bytes) = parts.remove(at);
        (name["files[0]:".len()..].to_string(), bytes)
    }

    /// Reads the parts the way a server does.
    fn parts(&self) -> Vec<(String, Vec<u8>)> {
        let kind = self.header("content-type").unwrap();
        let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
        let (mut rest, mark) = (&self.body[..], format!("--{boundary}"));
        assert!(rest.starts_with(mark.as_bytes()));
        rest = &rest[mark.len()..];
        let mut parts = Vec::new();
        while rest.starts_with(b"\r\n") {
            let head_end = find(rest, b"\r\n\r\n").unwrap();
            let head = String::from_utf8(rest[2..head_end].to_vec()).unwrap();
            let next = format!("\r\n{mark}");
            let content = &rest[head_end + 4..];
            let end = find(content, next.as_bytes()).unwrap();
            let value = |key: &str| {
                let at = head.find(&format!("{key}=\""))? + key.len() + 2;
                Some(head[at..].split('"').next()?.to_string())
            };
            let name = match value("filename") {
                Some(file) => format!("{}:{file}", value(" name").unwrap()),
                None => value(" name").unwrap(),
            };
            parts.push((name, content[..end].to_vec()));
            rest = &content[end + next.len()..];
        }
        assert_eq!(rest, b"--\r\n", "the end of the last part");
        parts
    }
}

fn find(all: &[u8], what: &[u8]) -> Option<usize> {
    all.windows(what.len()).position(|part| part == what)
}

/// What the test's Discord does with a request.
#[derive(Clone)]
pub enum Answer {
    Say(u16, String),
    /// With one more line in its head.
    SayWith(u16, String, String),
    /// Ends the connection once this much of the body has come.
    CutAfter(usize),
    /// Takes everything and ends the connection without a word.
    CutAtTheEnd,
    /// Takes this much of the body and then nothing for this long.
    StopAfter(usize, Duration),
    /// Takes everything and is silent for this long.
    Silence(Duration),
    /// Takes the body slowly: this long for each 64 KiB.
    Slowly(Duration, u16, String),
}

pub struct OurDiscord {
    pub base: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl OurDiscord {
    /// `answers` is asked with each request and how many came before it.
    pub fn new(answers: impl Fn(&Asked, usize) -> Answer + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/api/v10", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (all, answers) = (asked.clone(), Arc::new(answers));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (all, answers) = (all.clone(), answers.clone());
                std::thread::spawn(move || {
                    let _ = serve(stream, &all, &*answers);
                });
            }
        });
        Self { base, asked }
    }

    /// One that answers everything the same.
    pub fn always(status: u16, text: &str) -> Self {
        let text = text.to_string();
        Self::new(move |_, _| Answer::Say(status, text.clone()))
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    pub fn only(&self) -> Asked {
        let asked = self.asked();
        assert_eq!(asked.len(), 1, "{:?}", asked.iter().map(|it| &it.path).collect::<Vec<_>>());
        asked.into_iter().next().unwrap()
    }
}

fn serve(
    mut stream: TcpStream,
    all: &Mutex<Vec<Asked>>,
    answers: &dyn Fn(&Asked, usize) -> Answer,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split(' ');
    let method = words.next().unwrap_or_default().to_string();
    let path = words.next().unwrap_or_default();
    let mut asked = Asked {
        method,
        path: path.strip_prefix("/api/v10").unwrap_or(path).to_string(),
        ..Asked::default()
    };
    loop {
        line.clear();
        reader.read_line(&mut line)?;
        let Some((name, value)) = line.trim_end().split_once(": ") else { break };
        asked.headers.push((name.to_lowercase(), value.to_string()));
    }
    let length: usize = asked.header("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);

    // Before the body, because it says what happens to that. Nothing in it
    // counts for the answer, so the tests decide from the head.
    let before = all.lock().unwrap().len();
    let answer = answers(&asked, before);
    let (wanted, pause) = match &answer {
        Answer::CutAfter(bytes) | Answer::StopAfter(bytes, _) => (length.min(*bytes), None),
        Answer::Slowly(pause, ..) => (length, Some(*pause)),
        _ => (length, None),
    };
    let mut piece = vec![0; 64 * 1024];
    while asked.body.len() < wanted {
        let most = piece.len().min(wanted - asked.body.len());
        let read = reader.read(&mut piece[..most])?;
        if read == 0 {
            break;
        }
        asked.body.extend_from_slice(&piece[..read]);
        if let Some(pause) = pause {
            std::thread::sleep(pause * read as u32 / 65_536);
        }
    }
    all.lock().unwrap().push(asked);

    let (status, more, text) = match answer {
        Answer::CutAfter(_) | Answer::CutAtTheEnd => return Ok(()),
        Answer::StopAfter(_, long) | Answer::Silence(long) => {
            std::thread::sleep(long);
            return Ok(());
        }
        Answer::Say(status, text) | Answer::Slowly(_, status, text) => (status, None, text),
        Answer::SayWith(status, more, text) => (status, Some(more), text),
    };
    let more = more.map(|line| format!("{line}\r\n")).unwrap_or_default();
    write!(
        stream,
        "HTTP/1.1 {status} Whatever\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n{more}\r\n{text}",
        text.len()
    )?;
    stream.flush()?;
    // Until the other side has read it. Closing with something unread in the
    // socket would take the answer back.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    while reader.read(&mut piece).is_ok_and(|read| read > 0) {}
    Ok(())
}

/// Discord's answer to a clip, shortened to what counts and a bit more.
pub fn posted(message_id: &str, channel_id: &str) -> String {
    format!(
        r#"{{"id":"{message_id}","type":0,"content":"","channel_id":"{channel_id}","author":{{"id":"{ID}","username":"Trix clips","bot":true}},"attachments":[{{"id":"5","filename":"clip_1.mp4","size":3,"url":"{LINK}"}}],"webhook_id":"{ID}"}}"#
    )
}

pub const LINK: &str =
    "https://cdn.discordapp.com/attachments/3/5/clip_1.mp4?ex=6b2c4d50&is=6b2afbd0&hm=0123abcd&";

/// What Discord says when it does not do something.
pub fn error(code: u64, message: &str) -> String {
    format!(r#"{{"message": "{message}", "code": {code}}}"#)
}
