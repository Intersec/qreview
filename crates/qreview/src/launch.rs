//! The agent that the server starts, in a pseudo-terminal.
//!
//! One child per server. The page draws its terminal, so the agent looks
//! as it does in any terminal, and works for any vendor. The server only
//! carries bytes: it never reads what the agent prints.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, watch};

/// How much output the server keeps, so a page that reloads shows the
/// screen again.
const KEPT: usize = 1024 * 1024;

/// How long the agent has to stop after `SIGHUP`, before `SIGKILL`.
pub const STOP_GRACE: Duration = Duration::from_secs(3);

/// Where the agent process stands.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum State {
    #[default]
    Absent,
    Running,
    Exited,
    Failed,
}

/// What `GET /api/agent` answers.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: State,
    /// The exit code, once the agent exited by itself.
    pub code: Option<i32>,
    /// Why the agent failed to start, or the signal that stopped it.
    pub reason: Option<String>,
    /// None when the configuration names no agent.
    pub command: Option<Vec<String>>,
}

/// A piece of the terminal stream, as a page receives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    Data(Vec<u8>),
    /// A new process started: the page clears its screen.
    Reset,
}

/// What a page sends to the terminal.
#[derive(Debug)]
enum Input {
    Keys(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    NoCommand,
    Running,
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoCommand => write!(f, "no agent.command in the configuration"),
            Self::Running => write!(f, "the agent runs already"),
        }
    }
}

/// The agent that the server starts, stops, and starts again.
pub struct Launcher {
    command: Option<Vec<String>>,
    env: Vec<(String, String)>,
    cwd: PathBuf,
    inner: Mutex<Inner>,
    output: broadcast::Sender<Output>,
    status: watch::Sender<Status>,
}

#[derive(Default)]
struct Inner {
    kept: VecDeque<u8>,
    input: Option<mpsc::UnboundedSender<Input>>,
    /// The process group of the running agent: it leads its own session.
    group: Option<i32>,
    size: (u16, u16),
}

impl Launcher {
    pub fn new(
        command: Option<Vec<String>>,
        env: impl IntoIterator<Item = (String, String)>,
        cwd: PathBuf,
    ) -> Arc<Self> {
        let status = Status {
            command: command.clone(),
            ..Status::default()
        };
        Arc::new(Self {
            command,
            env: env.into_iter().collect(),
            cwd,
            inner: Mutex::new(Inner {
                size: (80, 24),
                ..Inner::default()
            }),
            output: broadcast::channel(256).0,
            status: watch::channel(status).0,
        })
    }

    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }

    /// Follows each change of the status: a start, an exit, a stop.
    pub fn watch(&self) -> watch::Receiver<Status> {
        self.status.subscribe()
    }

    /// Start the agent. A start that the system refuses, such as a command
    /// that is not on the `PATH`, is not an error: it is the `failed` state.
    pub fn start(self: &Arc<Self>) -> Result<(), StartError> {
        let argv = self.command.clone().ok_or(StartError::NoCommand)?;
        // Under the lock, so two starts that cross make one process.
        let mut inner = self.lock();
        if self.status.borrow().state == State::Running {
            return Err(StartError::Running);
        }
        inner.kept.clear();
        let _ = self.output.send(Output::Reset);

        match self.spawn(&argv, inner.size) {
            Ok((child, pty)) => {
                let group = child.id().and_then(|id| i32::try_from(id).ok());
                let (input, rx) = mpsc::unbounded_channel();
                inner.input = Some(input);
                inner.group = group;
                drop(inner);
                self.set(Status {
                    state: State::Running,
                    command: Some(argv),
                    ..Status::default()
                });
                self.run(child, pty, rx);
            }
            Err(error) => {
                drop(inner);
                self.set(Status {
                    state: State::Failed,
                    reason: Some(format!("cannot start {}: {error}", argv[0])),
                    command: Some(argv),
                    ..Status::default()
                });
            }
        }
        Ok(())
    }

    fn spawn(
        &self,
        argv: &[String],
        (cols, rows): (u16, u16),
    ) -> pty_process::Result<(tokio::process::Child, pty_process::Pty)> {
        let (pty, pts) = pty_process::open()?;
        pty.resize(pty_process::Size::new(rows, cols))?;
        // The binary of this server, for commands and a procedure of the
        // same release. A profile that rebuilds `PATH` leaves it alone.
        let exe = std::env::current_exe().unwrap_or_default();
        let mut command = pty_process::Command::new(&argv[0]);
        // The agent runs in this terminal, not in the herdr pane of qreview,
        // so it must not report itself as the agent of that pane.
        for (name, _) in std::env::vars_os() {
            if name.as_encoded_bytes().starts_with(b"HERDR_") {
                command = command.env_remove(name);
            }
        }
        let child = command
            .args(&argv[1..])
            .current_dir(&self.cwd)
            // What xterm.js understands, whatever terminal runs qreview.
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            // The procedure of the agent skips its start: a server runs.
            .env("QREVIEW_PANE", "1")
            .env("QREVIEW_BIN", exe)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .spawn(pts)?;
        Ok((child, pty))
    }

    /// The tasks of one process: one reads the terminal, one writes it,
    /// one waits for the exit.
    fn run(
        self: &Arc<Self>,
        mut child: tokio::process::Child,
        pty: pty_process::Pty,
        mut input: mpsc::UnboundedReceiver<Input>,
    ) {
        let (mut reader, mut writer) = pty.into_split();

        let me = Arc::clone(self);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 16 * 1024];
            // The read fails with EIO once no process holds the terminal.
            while let Ok(n) = reader.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                me.keep(&buf[..n]);
            }
        });

        tokio::spawn(async move {
            while let Some(message) = input.recv().await {
                match message {
                    Input::Keys(keys) => {
                        if writer.write_all(&keys).await.is_err() {
                            break;
                        }
                    }
                    Input::Resize { cols, rows } => {
                        let _ = writer.resize(pty_process::Size::new(rows, cols));
                    }
                }
            }
        });

        let me = Arc::clone(self);
        tokio::spawn(async move {
            let exit = child.wait().await;
            let mut inner = me.lock();
            inner.input = None;
            inner.group = None;
            drop(inner);
            let (code, reason) = match exit {
                Ok(status) => {
                    use std::os::unix::process::ExitStatusExt as _;
                    (
                        status.code(),
                        status
                            .signal()
                            .map(|signal| format!("stopped by signal {signal}")),
                    )
                }
                Err(error) => (None, Some(error.to_string())),
            };
            me.set(Status {
                state: State::Exited,
                code,
                reason,
                command: me.command.clone(),
            });
        });
    }

    fn keep(&self, bytes: &[u8]) {
        let mut inner = self.lock();
        inner.kept.extend(bytes);
        let over = inner.kept.len().saturating_sub(KEPT);
        inner.kept.drain(..over);
        // Sent under the lock, so a page that attaches gets each byte once.
        let _ = self.output.send(Output::Data(bytes.to_vec()));
    }

    /// The output kept so far, and the stream of what comes next, with no
    /// byte lost or sent twice between the two.
    pub fn attach(&self) -> (Vec<u8>, broadcast::Receiver<Output>) {
        let inner = self.lock();
        let kept = inner.kept.iter().copied().collect();
        (kept, self.output.subscribe())
    }

    /// Send keys to the agent. Nothing happens when no agent runs.
    pub fn write(&self, keys: Vec<u8>) {
        if let Some(input) = &self.lock().input {
            let _ = input.send(Input::Keys(keys));
        }
    }

    /// Change the size of the terminal, now and for the next start.
    pub fn resize(&self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        let mut inner = self.lock();
        inner.size = (cols, rows);
        if let Some(input) = &inner.input {
            let _ = input.send(Input::Resize { cols, rows });
        }
    }

    /// Stop the agent: `SIGHUP` to its process group, as a closed terminal
    /// sends, then `SIGKILL` once `grace` has passed.
    pub async fn stop(&self, grace: Duration) {
        let Some(group) = self.lock().group else {
            return;
        };
        signal(group, rustix::process::Signal::HUP);
        let mut status = self.watch();
        let exited = tokio::time::timeout(
            grace,
            status.wait_for(|status| status.state != State::Running),
        )
        .await
        .is_ok();
        if !exited {
            signal(group, rustix::process::Signal::KILL);
            let _ = status
                .wait_for(|status| status.state != State::Running)
                .await;
        }
        // A child of the agent may hold on after the agent left.
        signal(group, rustix::process::Signal::KILL);
    }

    fn set(&self, status: Status) {
        self.status.send_replace(status);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().expect("the agent state is poisoned")
    }
}

fn signal(group: i32, signal: rustix::process::Signal) {
    if let Some(pid) = rustix::process::Pid::from_raw(group) {
        // The group can be gone already.
        let _ = rustix::process::kill_process_group(pid, signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(10);

    fn sh(script: &str) -> Arc<Launcher> {
        let argv = vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()];
        Launcher::new(
            Some(argv),
            [("QREVIEW_TEST".to_owned(), "yes".to_owned())],
            std::env::temp_dir(),
        )
    }

    /// Read the stream until `text` shows up, and answer all that came.
    async fn read_until(rx: &mut broadcast::Receiver<Output>, text: &str) -> String {
        let mut seen = String::new();
        tokio::time::timeout(LONG, async {
            while !seen.contains(text) {
                if let Ok(Output::Data(bytes)) = rx.recv().await {
                    seen.push_str(&String::from_utf8_lossy(&bytes));
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no {text:?} in {seen:?}"));
        seen
    }

    async fn exited(launcher: &Launcher) -> Status {
        let mut status = launcher.watch();
        tokio::time::timeout(LONG, status.wait_for(|s| s.state != State::Running))
            .await
            .expect("the agent did not stop")
            .unwrap()
            .clone()
    }

    /// A zombie counts as gone: it is dead, and only waits for a reaper.
    fn alive(pid: i32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            stat.rsplit(')')
                .next()
                .is_some_and(|rest| !rest.trim_start().starts_with('Z'))
        })
    }

    #[tokio::test]
    async fn without_a_command_nothing_starts() {
        let launcher = Launcher::new(None, [], std::env::temp_dir());

        assert_eq!(launcher.start(), Err(StartError::NoCommand));
        assert_eq!(launcher.status().state, State::Absent);
        assert_eq!(launcher.status().command, None);
    }

    #[tokio::test]
    async fn the_agent_runs_in_a_terminal_and_keeps_its_exit_code() {
        let launcher = sh(
            "test -t 0 && echo tty=$QREVIEW_TEST:$QREVIEW_PANE:$TERM; echo bin=$QREVIEW_BIN.; exit 3",
        );
        let (_, mut rx) = launcher.attach();

        launcher.start().unwrap();

        let exe = std::env::current_exe().unwrap();
        let seen = read_until(&mut rx, &format!("bin={}.", exe.display())).await;
        assert!(seen.contains("tty=yes:1:xterm-256color"), "{seen}");
        let status = exited(&launcher).await;
        assert_eq!(status.state, State::Exited);
        assert_eq!(status.code, Some(3));
    }

    #[tokio::test]
    async fn the_agent_does_not_inherit_the_pane_of_herdr() {
        const NAME: &str = "launch::tests::the_agent_does_not_inherit_the_pane_of_herdr";
        // The tests share one environment, so the variables are set on a
        // second process that runs this test alone.
        if std::env::var("HERDR_PANE_ID").as_deref() != Ok("inherited") {
            let run = tokio::process::Command::new(std::env::current_exe().unwrap())
                .args([NAME, "--exact", "--nocapture"])
                .env("HERDR_PANE_ID", "inherited")
                .env("HERDR_ENV", "inherited")
                .output()
                .await
                .unwrap();
            let out = String::from_utf8_lossy(&run.stdout);
            let err = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "{out}{err}");
            // A name that matches no test succeeds too.
            assert!(out.contains("1 passed"), "{out}{err}");
            return;
        }

        let script = "echo pane=${HERDR_PANE_ID-unset} env=$HERDR_ENV end";
        let launcher = Launcher::new(
            Some(vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()]),
            [("HERDR_ENV".to_owned(), "configured".to_owned())],
            std::env::temp_dir(),
        );
        let (_, mut rx) = launcher.attach();

        launcher.start().unwrap();

        let seen = read_until(&mut rx, " end").await;
        assert!(seen.contains("pane=unset env=configured"), "{seen}");
    }

    #[tokio::test]
    async fn a_command_that_is_not_there_fails_and_says_why() {
        let launcher = Launcher::new(
            Some(vec!["qreview-no-such-agent".to_owned()]),
            [],
            std::env::temp_dir(),
        );

        launcher.start().unwrap();

        let status = launcher.status();
        assert_eq!(status.state, State::Failed);
        let reason = status.reason.unwrap();
        assert!(reason.contains("qreview-no-such-agent"), "{reason}");
    }

    #[tokio::test]
    async fn keys_reach_the_agent_and_the_size_is_its_terminal() {
        let launcher = sh("stty size; read line; echo got=$line");
        launcher.resize(100, 30);
        let (_, mut rx) = launcher.attach();
        launcher.start().unwrap();

        read_until(&mut rx, "30 100").await;
        launcher.resize(120, 40);
        launcher.write(b"hello\r".to_vec());

        read_until(&mut rx, "got=hello").await;
    }

    #[tokio::test]
    async fn a_page_that_attaches_late_gets_what_was_kept() {
        let launcher = sh("echo early; read line");
        let (_, mut rx) = launcher.attach();
        launcher.start().unwrap();
        read_until(&mut rx, "early").await;

        let (kept, _) = launcher.attach();

        assert!(String::from_utf8_lossy(&kept).contains("early"));
        launcher.stop(LONG).await;
    }

    #[tokio::test]
    async fn a_new_start_clears_the_screen_and_the_kept_output() {
        let launcher = sh("echo once");
        let (_, mut rx) = launcher.attach();
        launcher.start().unwrap();
        read_until(&mut rx, "once").await;
        exited(&launcher).await;

        launcher.start().unwrap();

        let mut reset = false;
        while let Ok(output) = rx.try_recv() {
            reset |= output == Output::Reset;
        }
        assert!(reset, "the page must clear its screen");
    }

    #[tokio::test]
    async fn a_second_start_while_it_runs_is_refused() {
        let launcher = sh("read line");
        launcher.start().unwrap();

        assert_eq!(launcher.start(), Err(StartError::Running));
        launcher.stop(LONG).await;
    }

    #[tokio::test]
    async fn stop_ends_the_whole_process_group() {
        let launcher = sh("sleep 100 & echo child=$! end; wait");
        let (_, mut rx) = launcher.attach();
        launcher.start().unwrap();
        let seen = read_until(&mut rx, " end").await;
        let child: i32 = seen
            .split("child=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|pid| pid.parse().ok())
            .unwrap_or_else(|| panic!("no pid in {seen:?}"));
        assert!(alive(child));

        launcher.stop(LONG).await;

        assert_eq!(launcher.status().state, State::Exited);
        // The grandchild is reaped by init, which takes a moment.
        tokio::time::timeout(LONG, async {
            while alive(child) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the child of the agent outlived the stop");
    }

    #[tokio::test]
    async fn an_agent_that_ignores_the_hangup_is_killed() {
        let launcher = sh("trap '' HUP; echo ready; exec sleep 100");
        let (_, mut rx) = launcher.attach();
        launcher.start().unwrap();
        read_until(&mut rx, "ready").await;

        launcher.stop(Duration::from_millis(200)).await;

        let status = launcher.status();
        assert_eq!(status.state, State::Exited);
        assert_eq!(status.reason.as_deref(), Some("stopped by signal 9"));
    }

    #[test]
    fn the_kept_output_has_a_limit() {
        let launcher = sh("true");
        launcher.keep(&vec![b'a'; KEPT]);
        launcher.keep(b"end");

        let (kept, _) = launcher.attach();

        assert_eq!(kept.len(), KEPT);
        assert!(kept.ends_with(b"end"));
    }
}
