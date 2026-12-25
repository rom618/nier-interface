use crate::engine::claude_code::tmux::shell_quote;

#[derive(Clone, Debug, PartialEq)]
pub enum HostCall {
    New { name: String, cwd: String, cols: u16, rows: u16, env: Vec<(String, String)>, argv: Vec<String> },
    Has(String),
    Kill(String),
    List,
    LoadBuffer { buffer: String },
    Paste { buffer: String, name: String },
    Input { name: String, bytes: Vec<u8> },
    Capture { name: String, history: u32 },
}

pub fn parse(args: &[String]) -> Result<HostCall, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["new-session", rest @ ..] => new_session(rest),
        ["has-session", "-t", target] => Ok(HostCall::Has(session(target)?)),
        ["kill-session", "-t", target] => Ok(HostCall::Kill(session(target)?)),
        ["list-sessions", "-F", "#{session_name}"] => Ok(HostCall::List),
        ["load-buffer", "-b", buffer, "-"] => Ok(HostCall::LoadBuffer { buffer: buffer.to_string() }),
        ["paste-buffer", "-p", "-d", "-b", buffer, "-t", target] => Ok(HostCall::Paste { buffer: buffer.to_string(), name: session(target)? }),
        ["send-keys", "-t", target, "-l", "--", text] => Ok(HostCall::Input { name: session(target)?, bytes: literal(text) }),
        ["send-keys", "-t", target, keys @ ..] => Ok(HostCall::Input { name: session(target)?, bytes: keys_bytes(keys)? }),
        ["capture-pane", "-p", "-t", target] => Ok(HostCall::Capture { name: session(target)?, history: 0 }),
        ["capture-pane", "-p", "-S", start, "-t", target] => {
            let history = start.strip_prefix('-').and_then(|n| n.parse().ok()).ok_or_else(|| format!("unknown capture-pane start: {start}"))?;
            Ok(HostCall::Capture { name: session(target)?, history })
        }
        [verb, ..] => Err(format!("unknown terminal command: {verb} {}", words[1..].join(" "))),
        [] => Err("empty terminal command".into()),
    }
}

fn session(target: &str) -> Result<String, String> {
    let name = target.strip_prefix('=').and_then(|t| t.strip_suffix(':'));
    name.map(str::to_string).ok_or_else(|| format!("unknown session target: {target}"))
}

fn new_session(mut rest: &[&str]) -> Result<HostCall, String> {
    let (mut name, mut cwd, mut cols, mut rows, mut env) = (None, None, None, None, Vec::new());
    let size = |v: &str| v.parse::<u16>().map_err(|_| format!("unknown new-session size: {v}"));
    loop {
        match rest {
            ["-d", tail @ ..] => rest = tail,
            ["-s", v, tail @ ..] => (name, rest) = (Some(v.to_string()), tail),
            ["-c", v, tail @ ..] => (cwd, rest) = (Some(v.to_string()), tail),
            ["-x", v, tail @ ..] => (cols, rest) = (Some(size(v)?), tail),
            ["-y", v, tail @ ..] => (rows, rest) = (Some(size(v)?), tail),
            ["-e", v, tail @ ..] => {
                let (key, value) = v.split_once('=').ok_or_else(|| format!("new-session -e without a value: {v}"))?;
                env.push((key.to_string(), value.to_string()));
                rest = tail;
            }
            [command] => {
                let argv = unquote(command)?;
                return match (name, cwd, cols, rows) {
                    (Some(name), Some(cwd), Some(cols), Some(rows)) => Ok(HostCall::New { name, cwd, cols, rows, env, argv }),
                    _ => Err("new-session needs -s, -c, -x and -y".into()),
                };
            }
            _ => return Err(format!("unknown new-session arguments: {}", rest.join(" "))),
        }
    }
}

/// Exact inverse of `tmux::shell_quote`: words of bare safe characters, `'...'` and `\'`, separated by spaces.
pub fn unquote(command: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => word.push(inner),
                        None => return Err("unterminated quote in the command".into()),
                    }
                }
            }
            '\\' if chars.next() == Some('\'') => word.get_or_insert_default().push('\''),
            bare if shell_quote(bare.encode_utf8(&mut [0; 4])) == bare.to_string() => word.get_or_insert_default().push(bare),
            other => return Err(format!("unquoted {other:?} in the command")),
        }
    }
    words.extend(word);
    Ok(words)
}

/// tmux reads a trailing `\;` as `;` (see `tmux::type_literal`).
fn literal(text: &str) -> Vec<u8> {
    match text.strip_suffix("\\;") {
        Some(head) => format!("{head};").into_bytes(),
        None => text.as_bytes().to_vec(),
    }
}

fn keys_bytes(keys: &[&str]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    for key in keys {
        bytes.extend_from_slice(key_bytes(key).ok_or_else(|| format!("unknown key: {key}"))?);
    }
    Ok(bytes)
}

pub fn key_bytes(key: &str) -> Option<&'static [u8]> {
    const DIGITS: &[u8; 10] = b"0123456789";
    Some(match key {
        "Enter" => b"\r",
        "Escape" => b"\x1b",
        "C-b" => b"\x02",
        "C-j" => b"\n",
        "C-u" => b"\x15",
        _ => {
            let [digit @ b'0'..=b'9'] = key.as_bytes() else { return None };
            std::slice::from_ref(&DIGITS[usize::from(digit - b'0')])
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::claude_code::tmux;

    fn input(bytes: &[u8]) -> HostCall {
        HostCall::Input { name: "nier-1".into(), bytes: bytes.to_vec() }
    }

    #[test]
    fn every_builder_of_tmux_is_understood() {
        let name = || "nier-1".to_string();
        let env = [("A".to_string(), "b=c d".to_string())];
        let command = ["claude".to_string(), "--tools".to_string(), String::new(), "it's".to_string()];
        let cases = [
            (
                tmux::new_session("nier-1", "/w d", &env, &command),
                HostCall::New { name: name(), cwd: "/w d".into(), cols: 200, rows: 50, env: env.to_vec(), argv: command.to_vec() },
            ),
            (tmux::load_buffer("nier-1-in"), HostCall::LoadBuffer { buffer: "nier-1-in".into() }),
            (tmux::paste_buffer("nier-1-in", "nier-1"), HostCall::Paste { buffer: "nier-1-in".into(), name: name() }),
            (tmux::type_literal("nier-1", "- é;"), input("- é;".as_bytes())),
            (tmux::press("nier-1", "Enter"), input(b"\r")),
            (tmux::press("nier-1", "Escape"), input(b"\x1b")),
            (tmux::press("nier-1", "C-b"), input(b"\x02")),
            (tmux::press("nier-1", "C-j"), input(b"\n")),
            (tmux::press("nier-1", "3"), input(b"3")),
            (tmux::press_times("nier-1", "C-u", 3), input(b"\x15\x15\x15")),
            (tmux::press_times("nier-1", "C-u", 0), input(b"")),
            (tmux::capture("nier-1"), HostCall::Capture { name: name(), history: 0 }),
            (tmux::capture_history("nier-1", 500), HostCall::Capture { name: name(), history: 500 }),
            (tmux::has_session("nier-1"), HostCall::Has(name())),
            (tmux::kill_session("nier-1"), HostCall::Kill(name())),
            (tmux::list_sessions(), HostCall::List),
        ];
        for (args, expected) in cases {
            assert_eq!(parse(&args), Ok(expected), "{args:?}");
        }
    }

    #[test]
    fn unquote_is_the_inverse_of_shell_quote() {
        let words = ["", "plain-1.2/x", "a b", "  ", "it's", "'", "''", "a\"b", "\"", "é ❯ 漢", ";", "a;", "\\", "a\\'b", "\\;", "line\nnext", "\n", "\t", "$HOME `x` | & > *"];
        for word in words {
            assert_eq!(unquote(&shell_quote(word)), Ok(vec![word.to_string()]), "{word:?}");
        }
        let joined = words.map(shell_quote).join(" ");
        assert_eq!(unquote(&joined), Ok(words.map(str::to_string).to_vec()));
    }

    #[test]
    fn a_command_shell_quote_cannot_have_written_is_refused() {
        for command in ["a|b", "'open", "a\\b", "\"a\"", "a\nb"] {
            assert!(unquote(command).is_err(), "{command:?}");
        }
    }

    #[test]
    fn typed_text_ending_in_semicolons_arrives_unchanged() {
        for text in ["a;", "a;;", "a\\;", "a;b", ";", "\\", "a\\"] {
            assert_eq!(parse(&tmux::type_literal("nier-1", text)), Ok(input(text.as_bytes())), "{text:?}");
        }
    }

    #[test]
    fn unknown_verbs_keys_and_shapes_are_named_errors() {
        let parsed = |words: &[&str]| parse(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>()).unwrap_err();
        assert!(parsed(&["resize-window", "-t", "=a:"]).contains("resize-window"));
        assert!(parsed(&["send-keys", "-t", "=a:", "C-z"]).contains("C-z"));
        assert!(parsed(&["send-keys", "-t", "=a:", "12"]).contains("12"));
        assert!(parsed(&["has-session", "-t", "a"]).contains("target: a"));
        assert!(parsed(&["capture-pane", "-p", "-e", "-t", "=a:"]).contains("-e"));
        assert!(parsed(&["new-session", "-d", "-s", "a", "prog"]).contains("-c"));
        assert!(parsed(&[]).contains("empty"));
    }
}
