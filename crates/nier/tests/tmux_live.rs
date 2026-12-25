#![cfg(unix)]
use nier::engine::claude_code::adapter::keystrokes;
use nier::engine::claude_code::tmux::{self, RealTmux, TmuxRunner};
use std::path::PathBuf;

const NAME: &str = "nier-semicolon-live";
const TEXT: &str = "was loaded);\nthe agent route;\nthe messages on the left;\nend \\;\nx;;";

#[tokio::test]
#[ignore = "needs tmux; run with TMUX_TMPDIR=<private folder> and --ignored"]
async fn typed_lines_keep_their_trailing_semicolons() {
    let tmp = PathBuf::from(std::env::var("TMUX_TMPDIR").expect("set TMUX_TMPDIR to a private folder so the test never touches the real tmux server"));
    assert!(tmp != PathBuf::from("/tmp"), "TMUX_TMPDIR must not be /tmp");
    let t = RealTmux;
    assert!(t.run(tmux::new_session(NAME, "/", &[], &["sh".into(), "-c".into(), "stty -echo; exec cat".into()]), None).await.unwrap().success);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    for call in keystrokes(NAME, TEXT) {
        assert!(t.run(call, None).await.unwrap().success);
    }
    assert!(t.run(tmux::press(NAME, "Enter"), None).await.unwrap().success);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let pane = t.run(tmux::capture(NAME), None).await.unwrap().stdout;
    t.run(tmux::kill_session(NAME), None).await.unwrap();
    let lines: Vec<&str> = pane.lines().take(5).collect();
    assert_eq!(lines, ["was loaded);", "the agent route;", "the messages on the left;", "end \\;", "x;;"]);
}
