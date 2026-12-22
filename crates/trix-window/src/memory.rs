//! What the window remembers from one start to the next. What the recorder has to
//! know is in its own `config.toml`, beside this file.

use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, Default)]
pub struct Memory {
    /// Without one, nothing is remembered.
    file: Option<PathBuf>,
}

impl Memory {
    pub fn of_windows() -> Self {
        let folder = std::env::var_os("APPDATA").map(PathBuf::from);
        Self { file: folder.map(|folder| folder.join("trix").join("window.json")) }
    }

    /// Full if there is nothing to be read: a file that is empty or broken must
    /// not open every clip silent.
    pub fn volume(&self) -> Option<u8> {
        let text = std::fs::read(self.file.as_ref()?).ok()?;
        let kept: Value = serde_json::from_slice(&text).ok()?;
        Some(kept.get("volume")?.as_f64()?.round().clamp(0.0, 100.0) as u8)
    }

    /// Not for the thread that draws.
    pub fn keep_volume(&self, level: u8) {
        let Some(file) = &self.file else { return };
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(file, format!("{{\"volume\":{level}}}\n")));
        if let Err(error) = written {
            tracing::debug!(%error, "the volume is not remembered");
        }
    }
}

impl From<&Path> for Memory {
    fn from(file: &Path) -> Self {
        Self { file: Some(file.to_path_buf()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_is_there_again() {
        let folder = std::env::temp_dir().join(format!("trix-memory-{}", std::process::id()));
        let file = folder.join("new").join("window.json");
        let memory = Memory::from(file.as_path());
        assert_eq!(memory.volume(), None, "nothing was ever kept");
        memory.keep_volume(35);
        assert_eq!(memory.volume(), Some(35));
        memory.keep_volume(0);
        assert_eq!(memory.volume(), Some(0));

        for (text, volume) in [
            ("", None),
            ("loud", None),
            ("{}", None),
            (r#"{"volume":"40"}"#, None),
            (r#"{"volume":null}"#, None),
            (r#"{"volume":42.6}"#, Some(43)),
            (r#"{"volume":250}"#, Some(100)),
            (r#"{"volume":-5}"#, Some(0)),
            (r#"{"volume":40,"more":true}"#, Some(40)),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(memory.volume(), volume, "{text}");
        }
        std::fs::remove_dir_all(&folder).unwrap();

        let none = Memory::default();
        none.keep_volume(35);
        assert_eq!(none.volume(), None);
    }
}
