//! Drive the real Windows CLI through system ConPTY. No shell, clipboard
//! or interactive desktop. Synchronize on output, not on frame timing.
#![cfg(windows)]
#[path = "tui_conpty/notes.rs"]
mod notes;
#[path = "support/cli.rs"]
mod support;

use conpty_oxide::{
    ConPtyBackend, SessionOptions, Size,
    tokio::{Command, Session},
};
use std::time::Duration;
use supermedicine::library::Library;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

// Win32 input mode sends distinct down and up records, including for F4.
fn key(vk: u8, scan: u8, ch: u8, flags: u16) -> String {
    format!("\x1b[{vk};{scan};{ch};1;{flags};1_\x1b[{vk};{scan};{ch};0;{flags};1_")
}

fn enter() -> String {
    key(13, 28, 13, 0)
}
fn esc() -> String {
    key(27, 1, 27, 0)
}
fn f4() -> String {
    key(115, 62, 0, 0)
}
const PASTE_ON: &str = "\x1b[?2004h";
const PASTE_OFF: &str = "\x1b[?2004l";

struct Terminal {
    pty: Session,
    transcript: Vec<u8>,
    root: std::path::PathBuf,
}

fn launch(cmd: &std::process::Command) -> Session {
    Command::new(cmd.get_program())
        .current_dir(cmd.get_current_dir().unwrap())
        .args(cmd.get_args())
        .env_clear()
        .envs(cmd.get_envs().filter_map(|(k, v)| v.map(|v| (k, v))))
        .spawn_with(
            SessionOptions::new()
                .size(Size::try_new(108, 30).unwrap())
                .backend(ConPtyBackend::system().unwrap()),
        )
        .unwrap()
}

#[tokio::test]
async fn log_view_prints_rows_in_a_terminal_and_keeps_the_pipe_protocol() {
    use supermedicine::journal::logs::Origin;
    let (_tmp, root) = support::sandbox();
    let lib = Library::open(root.join("data")).unwrap();
    for message in ["first", "second"] {
        lib.append_log(message, Some("review"), "INFO", Origin::Cli)
            .unwrap();
    }
    let mut cmd = support::cli(&root, &["log", "show", "--session-id", "review"]);
    let output = timeout(Duration::from_secs(15), launch(&cmd).collect_output())
        .await
        .unwrap()
        .unwrap();
    assert!(output.status().success());
    let text = String::from_utf8_lossy(output.as_bytes());
    assert!(text.contains("[INFO]LOG_MANUAL_ENTRY: first"));
    assert!(text.contains("[INFO]LOG_MANUAL_ENTRY: second"));
    assert!(!text.contains("\\n") && !text.contains("\"[INFO]"));

    let piped = cmd.output().unwrap();
    assert!(piped.status.success());
    let summary: String = serde_json::from_slice(&piped.stdout).unwrap();
    assert_eq!(summary.lines().count(), 2);
    let json = cmd.arg("--json").output().unwrap();
    assert!(json.status.success());
    let report: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(report["entries"][1]["message"], "second");
}

async fn scenario(run: impl AsyncFnOnce(Terminal, &Library)) {
    let (_tmp, root) = support::sandbox();
    let lib = Library::open(root.join("data")).unwrap();
    lib.create_workspace("lab", None).unwrap();
    let cmd = support::cli(&root, &["-w", "lab", "tui"]);
    // The managed session owns a kill-on-close Windows Job. Cancellation
    // drops it before the library and the disposable data directory.
    timeout(Duration::from_secs(30), async {
        let pty = launch(&cmd);
        let mut term = Terminal {
            pty,
            transcript: vec![],
            root,
        };
        term.expect("", "SuperMedicine").await;
        run(term, &lib).await;
    })
    .await
    .expect("TUI session timed out");
}

impl Terminal {
    // Match what the terminal host can see. Some system ConPTY versions
    // consume DECSET 2004 and deliver paste as ordinary key events.
    fn paste(&self, data: &str) -> String {
        if self.seen(PASTE_ON) {
            format!("\x1b[200~{data}\x1b[201~")
        } else {
            data.to_owned()
        }
    }

    fn seen(&self, mark: &str) -> bool {
        self.transcript
            .windows(mark.len())
            .any(|s| s == mark.as_bytes())
    }

    async fn expect(&mut self, keys: &str, mark: &str) {
        self.pty.write_all(keys.as_bytes()).await.unwrap();
        let mut from = self.transcript.len();
        let mut buf = [0; 8192];
        timeout(Duration::from_secs(10), async {
            loop {
                let n = self.pty.read(&mut buf).await.unwrap();
                assert_ne!(n, 0, "TUI exited before {mark:?}");
                self.transcript.extend_from_slice(&buf[..n]);
                assert!(self.transcript.len() <= 512 * 1024, "excessive TUI output");
                if self.transcript[from..]
                    .windows(mark.len())
                    .any(|s| s == mark.as_bytes())
                {
                    break;
                }
                // Keep partial UTF-8 and VT sequences across reads.
                from = from.max(self.transcript.len().saturating_sub(mark.len() - 1));
            }
        })
        .await
        .unwrap_or_else(|_| panic!("TUI did not emit {mark:?}"));
    }

    async fn finish(mut self, keys: &str) {
        self.pty.write_all(keys.as_bytes()).await.unwrap();
        let tail = self.pty.collect_output().await.unwrap();
        assert!(tail.status().success());
        self.transcript.extend_from_slice(tail.as_bytes());
        assert!(self.transcript.len() <= 512 * 1024, "excessive TUI output");
        let output = String::from_utf8_lossy(&self.transcript);
        for (on, off) in [("\x1b[?1049h", "\x1b[?1049l"), (PASTE_ON, PASTE_OFF)] {
            if let Some((_, rest)) = output.rsplit_once(on) {
                assert!(rest.contains(off), "terminal mode {on:?} left enabled");
            }
        }
    }

    async fn deletion_prompt(&mut self) {
        self.expect(&format!("2{}", key(46, 83, 0, 256)), "F4 确认")
            .await;
        assert!(self.seen("确认永久删除"));
    }
}

#[tokio::test]
async fn multiline_chat_paste_stays_a_draft_and_esc_returns_to_navigation() {
    scenario(async |mut term, _| {
        term.expect(
            &format!("5{}{}", enter(), term.paste("/clear\rYES\r")),
            "YES",
        )
        .await;
        // Ctrl+R must find the existing draft, not recall a previous question.
        term.expect(&key(82, 19, 18, 8), "已保留当前草稿").await;
        assert!(!term.seen("确认清空当前对话") && !term.seen("已清空当前问答"));
        term.finish(&format!("{}q", esc())).await;
    })
    .await;
}

#[tokio::test]
async fn unframed_paste_cannot_commit_a_note_even_with_a_trailing_newline() {
    scenario(async |mut term, lib| {
        term.expect(&format!("6{}draft|line1\r\nline2末\r", enter()), "末")
            .await;
        term.finish(&format!("{}q", esc())).await;
        assert!(lib.notes("lab", false).unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn pasting_the_exact_id_and_newlines_cannot_delete_a_workspace() {
    scenario(async |mut term, lib| {
        let original = lib.workspace("lab").unwrap();
        term.deletion_prompt().await;
        term.expect(&term.paste("lab\r\n"), "*").await;
        term.finish(&format!("{}q", esc())).await;
        assert_eq!(
            lib.workspace("lab").unwrap().instance_id,
            original.instance_id
        );
    })
    .await;
}

#[tokio::test]
async fn only_explicit_f4_commits_workspace_deletion() {
    scenario(async |mut term, lib| {
        let original = lib.workspace("lab").unwrap();
        term.deletion_prompt().await;
        term.expect("lab", "*").await;
        term.expect(&enter(), "F4 确认").await;
        assert_eq!(
            lib.workspace("lab").unwrap().instance_id,
            original.instance_id
        );
        term.expect(&f4(), "工作区已删除").await;
        assert!(lib.workspaces().unwrap().is_empty());
        term.finish("q").await;
        assert!(lib.workspaces().unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn f4_saves_exact_graphemes_and_ctrl_c_restores_the_terminal() {
    scenario(async |mut term, lib| {
        let payload = "汉字👩‍🔬e\u{301}🇨🇳";
        term.expect(&format!("6{}probe|{payload}{}改", enter(), enter()), "改")
            .await;
        assert!(lib.notes("lab", false).unwrap().is_empty());
        term.finish(&format!("{}\x03", f4())).await;
        let notes = lib.notes("lab", false).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "probe");
        assert_eq!(notes[0].summary, format!("{payload}改"));
    })
    .await;
}

#[path = "tui_conpty/archives.rs"]
mod archives;
