//! Stands in for `Trix.exe --share` in the tests of the recorder.
//!
//! Its argument is a folder. In there is a script for each kind of order,
//! `send.txt` and so on, with a step in each line: a word to say, `wait 50` for
//! that many milliseconds, `file` for something left behind in the work folder,
//! `hang` or `break`. What it was asked is added to `asked.txt`.

use std::io::{BufRead as _, Read as _, Write as _};
use std::path::PathBuf;
use std::time::Duration;

fn main() {
    let folder = PathBuf::from(std::env::args_os().nth(1).expect("the folder with the scripts"));
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).unwrap();
    std::fs::File::options()
        .append(true)
        .create(true)
        .open(folder.join("asked.txt"))
        .and_then(|mut asked| asked.write_all(line.as_bytes()))
        .unwrap();
    let order: serde_json::Value = serde_json::from_str(&line).unwrap();
    // Like the real one, it goes with whoever has started it.
    std::thread::spawn(|| {
        let _ = std::io::stdin().lock().read_to_end(&mut Vec::new());
        std::process::exit(1);
    });

    let kind = order["order"].as_str().unwrap();
    for step in std::fs::read_to_string(folder.join(format!("{kind}.txt"))).unwrap().lines() {
        match step.split_once(' ').unwrap_or((step, "")) {
            ("wait", ms) => std::thread::sleep(Duration::from_millis(ms.parse().unwrap())),
            ("file", _) => {
                let work = PathBuf::from(order["work"].as_str().unwrap());
                std::fs::create_dir_all(&work).unwrap();
                std::fs::write(work.join("small.mp4"), "half of it").unwrap();
            }
            ("hang", _) => std::thread::sleep(Duration::from_secs(3600)),
            ("break", _) => std::process::exit(3),
            _ => println!("{step}"),
        }
    }
}
