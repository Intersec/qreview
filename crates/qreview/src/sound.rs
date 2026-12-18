//! The sounds that the page plays when the agent is done.
//!
//! The page makes the bundled ones itself, from notes. A file in the sounds
//! directory of the user adds one, under its whole file name. The extension
//! in that name keeps it apart from a bundled name and from `none`.

use std::path::{Path, PathBuf};

/// The value that plays nothing.
pub const NONE: &str = "none";

/// The tunes of `web/src/sound.ts`. A test holds the two lists in step.
pub const BUNDLED: [&str; 4] = ["chime", "fanfare", "bell", "knock"];

const EXTENSIONS: [&str; 6] = ["mp3", "ogg", "opus", "wav", "flac", "m4a"];

/// The page decodes the whole file in memory.
const MAX_SIZE: u64 = 5 * 1024 * 1024;

/// What the sounds directory holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub files: Vec<String>,
    /// The files left out, as the terminal says them.
    pub problems: Vec<String>,
}

/// List the sound files of the directory. Other files are left alone: a
/// pack of sounds often comes with a license or a readme.
pub fn list(dir: &Path) -> Found {
    let mut found = Found::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let known = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
        if !known || name.starts_with('.') {
            continue;
        }
        match std::fs::metadata(&path) {
            Ok(meta) if !meta.is_file() => {}
            Ok(meta) if meta.len() > MAX_SIZE => found.problems.push(format!(
                "sound {}: the file is larger than 5 MiB",
                path.display()
            )),
            Ok(_) => found.files.push(name.to_owned()),
            Err(error) => found.problems.push(format!(
                "sound {}: cannot read the file: {error}",
                path.display()
            )),
        }
    }
    found
}

/// The bytes of one sound file, or `None` when the directory lists no such
/// name. The name comes from a request, so it never builds a path before it
/// is found in the list.
pub fn read(dir: &Path, name: &str) -> Option<Vec<u8>> {
    if !list(dir).files.iter().any(|file| file == name) {
        return None;
    }
    std::fs::read(dir.join(name)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_names_are_the_tunes_of_the_page() {
        let page = include_str!("../../../web/src/sound.ts");
        let tunes = page.split_once("const TUNES").unwrap().1;
        let tunes = tunes.split_once("\n};").unwrap().0;
        let names: Vec<&str> = tunes
            .lines()
            .filter_map(|line| line.strip_prefix("  ")?.split_once(": ["))
            .map(|(name, _)| name)
            .collect();

        assert_eq!(names, BUNDLED);
    }

    #[test]
    fn the_directory_lists_its_sounds_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["Ding dong.MP3", "a.wav", "LICENSE.txt", ".hidden.ogg"] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        std::fs::create_dir(dir.path().join("pack.ogg")).unwrap();
        let big = std::fs::File::create(dir.path().join("big.wav")).unwrap();
        big.set_len(MAX_SIZE + 1).unwrap();

        let found = list(dir.path());

        assert_eq!(found.files, ["Ding dong.MP3", "a.wav"]);
        assert_eq!(found.problems.len(), 1, "{:?}", found.problems);
        assert!(found.problems[0].contains("big.wav"));
    }

    #[test]
    fn a_name_never_leaves_the_directory() {
        let top = tempfile::tempdir().unwrap();
        let dir = top.path().join("sounds");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("in.wav"), "in").unwrap();
        std::fs::write(top.path().join("out.wav"), "out").unwrap();

        assert_eq!(read(&dir, "in.wav").as_deref(), Some(&b"in"[..]));
        assert_eq!(read(&dir, "../out.wav"), None);
    }
}
