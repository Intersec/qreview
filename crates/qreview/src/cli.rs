//! The command line.

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(name = "qreview", version = qreview::version::LONG, about, long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,

    /// A revision, a `revA..revB` range, or the address of a change of
    /// Gerrit. The current series by default.
    pub rev: Option<String>,

    /// The base of the series. It wins over every other rule.
    #[arg(long, value_name = "REV")]
    pub base: Option<String>,

    /// A commit to treat as an older patch set of a change. Repeatable.
    #[arg(long = "prev", value_name = "SHA")]
    pub prev: Vec<String>,

    /// Do not ask Gerrit for the patch sets already pushed.
    #[arg(long)]
    pub no_gerrit: bool,

    /// Start the agent of `agent.command` with the server.
    #[arg(long, conflicts_with = "no_agent")]
    pub agent: bool,

    /// Do not start the agent, whatever `agent.autostart` says.
    #[arg(long)]
    pub no_agent: bool,

    /// Do not show the tracked changes that are not committed.
    #[arg(long)]
    pub no_worktree: bool,

    /// Print the URL, open no browser.
    #[arg(long)]
    pub no_open: bool,

    /// Print the series and the files of every change before the URL.
    #[arg(short, long)]
    pub verbose: bool,

    /// Print, on standard error, what every piece of work costs.
    #[arg(long)]
    pub trace: bool,

    /// The port to listen on. 0 asks the system for a free one.
    #[arg(long, default_value_t = 0)]
    pub port: u16,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Print the review as Markdown, to paste into a session.
    Export {
        /// One change. The whole series when it is missing.
        #[arg(long, value_name = "CHANGE-ID")]
        key: Option<String>,
        /// The open threads as JSON, each comment with its id.
        #[arg(long)]
        json: bool,
    },

    /// List the changes this repository has a review for.
    List,

    /// Write a remark as the agent, on the server of this repository.
    Comment {
        /// `<file>`, `<file>:<side>:<line>` or `<file>:<side>:<from>-<to>`.
        /// The side is `old` or `new`.
        place: String,
        /// The text. `-` reads it from standard input.
        #[arg(long)]
        body: String,
        /// The change. The newest change that touches the file by default.
        #[arg(long, value_name = "CHANGE-ID")]
        key: Option<String>,
        /// Stage the remark for Gerrit. The user sends it from the page.
        /// On the change of a colleague, it is staged without the flag
        /// wherever Gerrit holds the version.
        #[arg(long)]
        gerrit: bool,
    },

    /// Write the remark for Gerrit that the user asked for, at the place
    /// of a thread, staged. The user sends it from the page.
    Stage {
        /// The id of a comment of the thread. `gerrit:<id>` names a thread
        /// of Gerrit: the remark is then a reply in that thread.
        id: String,
        /// The text, for the author of the change. `-` reads it from
        /// standard input.
        #[arg(long)]
        body: String,
        /// Resolve the thread of Gerrit that the remark answers.
        #[arg(long)]
        resolve: bool,
    },

    /// Reply to a thread as the agent.
    Reply {
        /// The id of a comment of the thread. `gerrit:<id>` names a thread
        /// of Gerrit: the reply stays in qreview.
        id: String,
        /// The text. `-` reads it from standard input.
        #[arg(long)]
        body: String,
        /// Check the Done box of the thread.
        #[arg(long)]
        done: bool,
        /// Wait for the reader: a question, or a problem to solve with them.
        #[arg(long)]
        blocked: bool,
    },

    /// Wait for the next remarks and replies of the reader, and print them
    /// as JSON. Exits 1 when the time runs out.
    Wait {
        /// The `next` number of the last wait. Now by default.
        #[arg(long)]
        after: Option<u64>,
        /// Seconds to wait. No limit by default.
        #[arg(long)]
        timeout: Option<u64>,
        /// Your name, such as `Claude`. A draft of Gerrit that you wrote
        /// starts with `From <name>:`.
        #[arg(long, value_name = "NAME")]
        agent: Option<String>,
    },

    /// Read the repository again, as the refresh button does.
    Refresh,

    /// Print as JSON the version that the page shows, the series, and the
    /// `HEAD` of this worktree. "This commit" is that version, not `HEAD`.
    Target,

    /// Declare a commit the new version of another one, after an amend, and
    /// move the threads of the old version onto it.
    Migrate {
        /// The commit before the amend.
        #[arg(long, value_name = "SHA")]
        from: String,
        /// The commit after the amend. HEAD by default.
        #[arg(long, value_name = "SHA")]
        to: Option<String>,
        /// Threads to close with a Done reply, as ids separated by commas.
        #[arg(long, value_name = "IDS")]
        done: Vec<String>,
        /// A thread to ask the reader about, as `<id>=<text>`. Repeatable.
        #[arg(long, value_name = "ID=TEXT")]
        blocked: Vec<String>,
    },

    /// Report a remark that the user sent from the page, and that you
    /// created as a draft on Gerrit with your own tools. Only a remark of a
    /// `send` event is taken.
    Sent {
        /// The id of the remark, as the `send` event gives it.
        id: String,
        /// The id that Gerrit gave the draft.
        #[arg(long, value_name = "ID", conflicts_with = "error")]
        draft: Option<String>,
        /// Gerrit refused the draft: why. The remark stays staged, and the
        /// page shows the error.
        #[arg(long, value_name = "TEXT")]
        error: Option<String>,
    },

    /// Give qreview the comments of Gerrit that you read on a change with
    /// your own tools, when qreview has no credentials for Gerrit. They
    /// show as threads of Gerrit.
    Feed {
        /// The change, as the `key` of the export.
        #[arg(long, value_name = "CHANGE-ID")]
        key: String,
        /// A JSON file of the comments: the map of `GET …/comments`, or a
        /// list of comments that each name their `path`. `-` reads
        /// standard input.
        #[arg(long, value_name = "FILE")]
        comments: String,
        /// A JSON file of the drafts of the user, in the same shapes.
        #[arg(long, value_name = "FILE")]
        drafts: Option<String>,
    },

    /// Print the procedure that an agent follows to review with this
    /// release.
    Skill,
}

impl Cli {
    /// Whether the agent starts with the server: the flags of this run
    /// first, then `agent.autostart`.
    pub fn starts_agent(&self, autostart: bool) -> bool {
        !self.no_agent && (self.agent || autostart)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// The subcommands that the procedure names in its code: inline code
    /// that opens with `qreview `, and the lines of a code block.
    fn named_commands(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut in_block = false;

        for line in text.lines() {
            if line.trim_start().starts_with("```") {
                in_block = !in_block;
                continue;
            }
            let calls: Vec<&str> = match in_block {
                true => line.strip_prefix("qreview ").into_iter().collect(),
                false => line.split("`qreview ").skip(1).collect(),
            };
            for call in calls {
                let word: String = call
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || *c == '-')
                    .collect();
                // An option or a placeholder such as `<rev>` is no command.
                if !word.is_empty() && !word.starts_with('-') {
                    found.push(word);
                }
            }
        }
        found
    }

    #[test]
    fn the_procedure_names_only_commands_of_this_release() {
        let cli = Cli::command();
        let named = named_commands(qreview::agent::SKILL);

        assert!(named.contains(&"wait".to_owned()), "{named:?}");
        for word in named {
            assert!(
                cli.find_subcommand(&word).is_some(),
                "the procedure names `qreview {word}`, which this release does not have"
            );
        }
    }

    #[test]
    fn a_wait_has_no_time_limit_by_default() {
        // An agent wakes up, and spends tokens, each time its wait runs out.
        let cli = Cli::try_parse_from(["qreview", "wait"]).unwrap();

        assert!(matches!(
            cli.command,
            Some(Command::Wait { timeout: None, .. })
        ));
    }

    #[test]
    fn the_flags_of_the_run_win_over_autostart() {
        let parse = |args: &[&str]| Cli::try_parse_from(args).unwrap();

        assert!(!parse(&["qreview"]).starts_agent(false), "off by default");
        assert!(parse(&["qreview"]).starts_agent(true));
        assert!(parse(&["qreview", "--agent"]).starts_agent(false));
        assert!(!parse(&["qreview", "--no-agent"]).starts_agent(true));
        assert!(Cli::try_parse_from(["qreview", "--agent", "--no-agent"]).is_err());
    }

    #[test]
    fn a_sent_remark_names_its_draft_or_the_error() {
        let parse = |args: &[&str]| Cli::try_parse_from(args).map(|cli| cli.command);

        assert!(matches!(
            parse(&["qreview", "sent", "c-1", "--draft", "d1"]),
            Ok(Some(Command::Sent { draft: Some(d), error: None, .. })) if d == "d1"
        ));
        assert!(matches!(
            parse(&["qreview", "sent", "c-1", "--error", "no such patch set"]),
            Ok(Some(Command::Sent {
                draft: None,
                error: Some(_),
                ..
            }))
        ));
        assert!(matches!(
            parse(&["qreview", "sent", "c-1"]),
            Ok(Some(Command::Sent {
                draft: None,
                error: None,
                ..
            }))
        ));
        assert!(parse(&["qreview", "sent", "c-1", "--draft", "d1", "--error", "x"]).is_err());
    }

    #[test]
    fn a_feed_names_its_change_and_its_comments() {
        let cli =
            Cli::try_parse_from(["qreview", "feed", "--key", "I1", "--comments", "-"]).unwrap();

        assert!(matches!(
            cli.command,
            Some(Command::Feed { key, comments, drafts: None }) if key == "I1" && comments == "-"
        ));
        assert!(Cli::try_parse_from(["qreview", "feed", "--key", "I1"]).is_err());
    }

    #[test]
    fn a_placeholder_or_an_option_is_no_command() {
        let text = "Run `qreview <rev>` or `qreview --base x`.\n```sh\nqreview wait\n```\n";

        assert_eq!(named_commands(text), ["wait"]);
    }
}
