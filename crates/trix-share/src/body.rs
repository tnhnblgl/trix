//! What goes to Discord with a clip: some JSON, and the file.

use std::fs::File;
use std::hash::{BuildHasher as _, RandomState};
use std::io::{Chain, Cursor, Read, Result, Take};
use std::path::Path;

use serde_json::Value;

/// What comes before the file, the file, and what comes after it.
type Parts = Chain<Chain<Cursor<Vec<u8>>, Take<File>>, Cursor<Vec<u8>>>;

/// The body of the request, read piece by piece from the file. How long it is
/// has to be known before, because Discord wants to hear that first.
pub(crate) struct Body<'a> {
    parts: Parts,
    boundary: String,
    total: u64,
    /// How much was read, which is how much has gone out.
    sent: u64,
    report: &'a mut dyn FnMut(u64, u64),
}

impl<'a> Body<'a> {
    pub(crate) fn new(
        message: &Value,
        file: &Path,
        file_name: &str,
        report: &'a mut dyn FnMut(u64, u64),
    ) -> Result<Self> {
        let file = File::open(file)?;
        let size = file.metadata()?.len();
        // It must not be in the video. Nobody can guess it, so nobody can have put
        // it there.
        let random = || RandomState::new().hash_one(size);
        let boundary = format!("trix-{:016x}{:016x}", random(), random());
        let head = format!(
            "--{boundary}\r\n\
             Content-Disposition: form-data; name=\"payload_json\"\r\n\
             Content-Type: application/json\r\n\
             \r\n\
             {message}\r\n\
             --{boundary}\r\n\
             Content-Disposition: form-data; name=\"files[0]\"; filename=\"{file_name}\"\r\n\
             Content-Type: video/mp4\r\n\
             \r\n"
        );
        let tail = format!("\r\n--{boundary}--\r\n");
        let total = head.len() as u64 + size + tail.len() as u64;
        let parts = Cursor::new(head.into_bytes()).chain(file.take(size));
        Ok(Self {
            parts: parts.chain(Cursor::new(tail.into_bytes())),
            boundary,
            total,
            sent: 0,
            report,
        })
    }

    pub(crate) fn content_type(&self) -> String {
        format!("multipart/form-data; boundary={}", self.boundary)
    }

    pub(crate) const fn total(&self) -> u64 {
        self.total
    }

    /// Whether nothing is left. The answer is all that is missing then.
    pub(crate) const fn is_out(&self) -> bool {
        self.sent >= self.total
    }
}

impl Read for Body<'_> {
    fn read(&mut self, into: &mut [u8]) -> Result<usize> {
        let read = self.parts.read(into)?;
        self.sent += read as u64;
        if read > 0 {
            (self.report)(self.sent, self.total);
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn it_is_as_long_as_it_says_and_the_file_is_in_it() {
        let path = std::env::temp_dir().join(format!("trix-body-{}.mp4", std::process::id()));
        let video: Vec<u8> = (0..100_000u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(&path, &video).unwrap();

        let mut heard = Vec::new();
        let mut report = |sent, total| heard.push((sent, total));
        let message = json!({"content": "Ace · çığ \"1\"\r\n"});
        let mut body = Body::new(&message, &path, "clip_1.mp4", &mut report).unwrap();
        let (total, kind) = (body.total(), body.content_type());
        assert!(!body.is_out());
        let mut whole = Vec::new();
        body.read_to_end(&mut whole).unwrap();
        assert!(body.is_out());
        let _ = std::fs::remove_file(&path);

        assert_eq!(whole.len() as u64, total);
        assert_eq!(heard.last(), Some(&(total, total)));
        assert!(heard.is_sorted());

        let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
        let head = "Content-Disposition: form-data; name=\"files[0]\"; filename=\"clip_1.mp4\"\r\n\
                    Content-Type: video/mp4\r\n\r\n";
        let at = whole.windows(head.len()).position(|part| part == head.as_bytes()).unwrap();
        let before = String::from_utf8(whole[..at].to_vec()).unwrap();
        assert_eq!(
            before,
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\n\
                 Content-Type: application/json\r\n\r\n{message}\r\n--{boundary}\r\n"
            )
        );
        let from = at + head.len();
        assert_eq!(&whole[from..from + video.len()], video);
        assert_eq!(&whole[from + video.len()..], format!("\r\n--{boundary}--\r\n").as_bytes());
    }

    #[test]
    fn no_two_have_the_same_boundary() {
        let file = std::env::current_exe().unwrap();
        let boundary = || Body::new(&json!({}), &file, "a.mp4", &mut |_, _| ()).unwrap().boundary;
        assert_ne!(boundary(), boundary());
    }
}
