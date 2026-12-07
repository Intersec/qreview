//! The address that the server prints is a promise: the commands of an
//! agent find the server from that line on. A test of the browser runs an
//! agent command as soon as it reads the line.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The server, killed when the test ends, whether it passed or not.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn git(repo: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(repo)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed");
}

/// The address files under the state directory.
fn addresses(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|entry| {
            let path = entry.path();
            match path.is_dir() {
                true => addresses(&path),
                false => {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    match name.starts_with("server-") && name.ends_with(".json") {
                        true => vec![path],
                        false => Vec::new(),
                    }
                }
            }
        })
        .collect()
}

#[test]
fn the_address_is_written_before_the_url_is_printed() {
    let base = tempfile::tempdir().unwrap();
    let repo = base.path().join("repo");
    let state = base.path().join("state");
    let config = base.path().join("config");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(config.join("qreview")).unwrap();
    // No test asks the home of qreview for a newer release.
    std::fs::write(
        config.join("qreview").join("config.json"),
        r#"{"update":{"url":""}}"#,
    )
    .unwrap();

    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "author@example.com"]);
    git(&repo, &["config", "user.name", "Author"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
    git(&repo, &["commit", "-q", "-a", "-m", "two"]);

    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_qreview"))
            .args(["--no-open", "--port", "0", "--no-gerrit"])
            .current_dir(&repo)
            .env("XDG_STATE_HOME", &state)
            .env("XDG_CONFIG_HOME", &config)
            .env_remove("QREVIEW_SITE_CONFIG")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    let stdout = server.0.stdout.take().unwrap();
    let printed = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .find(|line| line.starts_with("qreview is at "));
    assert!(printed.is_some(), "the server printed no address");

    assert_eq!(addresses(&state).len(), 1, "no address file after the URL");
}
