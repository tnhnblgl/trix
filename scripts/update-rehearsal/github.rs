//! A GitHub that has one release of Trix, on this computer only.
//!
//! It answers what the updaters ask, the way GitHub does: the newest release as JSON, and
//! for a file first another address. `github.exe <port> <tag> <folder with the files>`

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};

const REPO: &str = "tnhnblgl/trix";

fn main() {
    let mut args = std::env::args().skip(1);
    let mut next = |what: &str| args.next().unwrap_or_else(|| panic!("{what} is missing"));
    let port: u16 = next("the port").parse().expect("a port");
    let (tag, folder) = (next("the tag"), PathBuf::from(next("the folder")));
    // Nobody else on the network can reach it, so the firewall has nothing to ask.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("the port is free");
    println!("ready");
    for stream in listener.incoming().flatten() {
        if let Err(error) = answer(stream, port, &tag, &folder) {
            println!("could not answer: {error}");
        }
    }
}

fn answer(mut stream: TcpStream, port: u16, tag: &str, folder: &Path) -> std::io::Result<()> {
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    let request = lines.next().transpose()?.unwrap_or_default();
    let mut named = false;
    // To the empty line at its end.
    for line in lines.map_while(Result::ok).take_while(|line| !line.is_empty()) {
        named |= line.to_ascii_lowercase().starts_with("user-agent: trix/");
    }
    println!("{request}");
    let path = request.split(' ').nth(1).unwrap_or_default();
    let here = format!("http://127.0.0.1:{port}");
    let releases = format!("/{REPO}/releases/download/{tag}/");

    // GitHub refuses whoever does not say who they are.
    if !named {
        return send(&mut stream, "403 Forbidden", "", b"no user agent");
    }
    if path == format!("/repos/{REPO}/releases/latest") {
        let mut assets = Vec::new();
        for file in fs::read_dir(folder)? {
            let file = file?;
            let (name, size) = (file.file_name().to_string_lossy().to_string(), file.metadata()?.len());
            assets.push(format!(
                r#"{{"name":"{name}","size":{size},"browser_download_url":"{here}{releases}{name}"}}"#
            ));
        }
        let page = format!("https://github.com/{REPO}/releases/tag/{tag}");
        let assets = assets.join(",");
        let body = format!(r#"{{"tag_name":"{tag}","html_url":"{page}","assets":[{assets}]}}"#);
        return send(&mut stream, "200 OK", "Content-Type: application/json\r\n", body.as_bytes());
    }
    if let Some(name) = path.strip_prefix(&releases) {
        let there = format!("Location: {here}/content/{name}\r\n");
        return send(&mut stream, "302 Found", &there, b"");
    }
    match path.strip_prefix("/content/").map(|name| fs::read(folder.join(name))) {
        Some(Ok(file)) => send(&mut stream, "200 OK", "", &file),
        _ => send(&mut stream, "404 Not Found", "", b"nothing here"),
    }
}

fn send(stream: &mut TcpStream, status: &str, headers: &str, body: &[u8]) -> std::io::Result<()> {
    let length = body.len();
    write!(stream, "HTTP/1.1 {status}\r\n{headers}Content-Length: {length}\r\nConnection: close\r\n\r\n")?;
    stream.write_all(body)?;
    stream.flush()
}
