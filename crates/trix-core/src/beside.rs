//! What the files beside `config.toml` have in common.
//!
//! What came after 1.x is kept beside that file and not in it. It is refused as
//! a whole over a key it does not know, so an older Trix that somebody goes back
//! to would lose every setting.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

/// Where such a file is, given where the settings are. Derived, so that a test
/// with settings of its own has all of them for itself.
pub(crate) fn beside(config_path: &Path, name: &str) -> PathBuf {
    config_path.with_file_name(name)
}

/// What is in it, or `None` if there is no such file.
pub(crate) fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Writes all of it to a file beside `path` and puts that in its place, so a
/// crash in between loses nothing.
pub(crate) fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating {}", folder.display()))?;
    }
    let new = path.with_extension("toml.new");
    std::fs::write(&new, text).with_context(|| format!("writing {}", new.display()))?;
    std::fs::rename(&new, path).with_context(|| format!("renaming into {}", path.display()))
}

/// Moves a file nobody could read out of the way of the next one, and says
/// where it is now: somebody typed what is in there. `None` if it is gone.
pub fn set_aside(path: &Path) -> Result<Option<PathBuf>> {
    let aside = path.with_extension("toml.unreadable");
    match std::fs::rename(path, &aside) {
        Ok(()) => Ok(Some(aside)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("moving {} out of the way", path.display())),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A folder of its own for each test, gone when the test is over.
    pub(crate) struct Scratch(pub PathBuf);

    impl Scratch {
        pub(crate) fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("trix-beside-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        /// Where the settings would be.
        pub(crate) fn config(&self) -> PathBuf {
            self.0.join("config.toml")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_is_written_whole_and_leaves_nothing_lying_about() {
        let scratch = Scratch::new("whole");
        let path = beside(&scratch.config(), "things.toml");
        assert_eq!(read(&path).unwrap(), None);
        for text in ["a = 1\n", "a = 2\n"] {
            write(&path, text).unwrap();
            assert_eq!(read(&path).unwrap().as_deref(), Some(text));
        }
        let left: Vec<_> = std::fs::read_dir(&scratch.0).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "{left:?}");
    }
}
