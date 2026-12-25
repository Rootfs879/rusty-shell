//! Zsh-like line editing: highlighting, autosuggestions, completion, history.
use super::config;
use rustyline::completion::{Completer, FilenameCompleter, Pair};
use rustyline::error::ReadlineError;
use rustyline::highlight::{CmdKind, Highlighter};
use rustyline::hint::HistoryHinter;
use rustyline::history::DefaultHistory;
use rustyline::{CompletionType, Config, Context, Editor};
use rustyline::{Helper, Hinter, Validator};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::{env, fs};

const BUILTINS: &[&str] = &["break", "continue", "if", "then", "elif", "else", "fi",
    "for", "while", "until", "do", "done", "!","cd", "pwd", "exit", "export", "unset", "history",
    "alias", "unalias", "jobs", "fg", "bg"];
const GREEN: &str = "32";
const WHITE: &str = "37";
const YELLOW: &str = "33";
const BLUE: &str = "34";
const MAGENTA: &str = "35";
const CYAN: &str = "36";
const GRAY: &str = "90";

#[derive(Helper, Hinter, Validator)]
struct ShellHelper {
    files: FilenameCompleter,
    #[rustyline(Hinter)]
    hints: HistoryHinter,
    /// Builtins, aliases, and executables found in PATH.
    commands: BTreeSet<String>,
    /// Cached PATH scan, redone only when PATH changes.
    system: BTreeSet<String>,
    path: Option<std::ffi::OsString>,
}

fn paint(text: &str, color: &str) -> String {
    format!("\x1b[{color}m{text}\x1b[0m")
}

fn is_executable(path: &std::path::Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn is_separator(c: char) -> bool {
    matches!(c, '|' | '&' | ';')
}

impl Completer for ShellHelper {
    type Candidate = Pair;

    fn complete(&self, line: &str, pos: usize, ctx: &Context<'_>) -> rustyline::Result<(usize, Vec<Pair>)> {
        let before = &line[..pos];
        let start = before
            .rfind(|c: char| c.is_whitespace() || is_separator(c))
            .map_or(0, |i| i + 1);
        let word = &before[start..];
        let head = before[..start].trim_end();
        if (head.is_empty() || head.ends_with(is_separator)) && !word.contains('/') {
            let found = self.commands.iter()
                .filter(|c| c.starts_with(word))
                .map(|c| Pair { display: c.clone(), replacement: format!("{c} ") })
                .collect();
            return Ok((start, found));
        }
        self.files.complete(line, pos, ctx)
    }
}

impl Highlighter for ShellHelper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        let mut out = String::new();
        let mut command = true;
        let mut rest = line;
        while let Some(c) = rest.chars().next() {
            let len;
            if c.is_whitespace() {
                len = c.len_utf8();
                out.push(c);
            } else if is_separator(c) || c == '<' || c == '>' {
                len = 1;
                command = is_separator(c);
                out.push_str(&paint(&rest[..len], MAGENTA));
            } else if c == '\'' || c == '"' {
                len = rest[1..].find(c).map_or(rest.len(), |i| i + 2);
                command = false;
                out.push_str(&paint(&rest[..len], YELLOW));
            } else if c == '#' {
                len = rest.len();
                out.push_str(&paint(rest, GRAY));
            } else {
                len = rest
                    .find(|c: char| c.is_whitespace() || is_separator(c) || "<>'\"".contains(c))
                    .unwrap_or(rest.len());
                let word = &rest[..len];
                let color = if command {
                    let known = self.commands.contains(word)
                        || (word.contains('/') && is_executable(word.as_ref()));
                    Some(if known { GREEN } else { WHITE })
                } else if word.starts_with('$') {
                    Some(CYAN)
                } else if word.starts_with('-') {
                    Some(BLUE)
                } else {
                    None
                };
                command = command && ["if", "then", "elif", "else", "while", "until", "do", "!"].contains(&word);
                match color {
                    Some(color) => out.push_str(&paint(word, color)),
                    None => out.push_str(word),
                }
            }
            rest = &rest[len..];
        }
        Cow::Owned(out)
    }

    fn highlight_prompt<'b, 's: 'b, 'p: 'b>(&'s self, prompt: &'p str, _default: bool) -> Cow<'b, str> {
        Cow::Owned(paint(prompt, "1;36"))
    }

    fn highlight_hint<'h>(&self, hint: &'h str) -> Cow<'h, str> {
        Cow::Owned(paint(hint, GRAY))
    }

    fn highlight_char(&self, _line: &str, _pos: usize, _kind: CmdKind) -> bool {
        true // redraw on every key so colors stay current
    }
}

pub enum Input {
    Line(String),
    Interrupted,
    End,
}

pub struct LineEditor(Editor<ShellHelper, DefaultHistory>);

impl LineEditor {
    pub fn new() -> rustyline::Result<Self> {
        let settings = Config::builder().completion_type(CompletionType::List).build();
        let mut rl: Editor<ShellHelper, DefaultHistory> = Editor::with_config(settings)?;
        rl.set_helper(Some(ShellHelper {
            files: FilenameCompleter::new(),
            hints: HistoryHinter::new(),
            commands: BTreeSet::new(),
            system: BTreeSet::new(),
            path: None,
        }));
        if let Some(path) = config::history_path() {
            let _ = rl.load_history(&path); // missing on first run
        }
        Ok(Self(rl))
    }

    /// Rebuilds the list of known commands before a new prompt.
    pub fn refresh<'a>(&mut self, aliases: impl Iterator<Item = &'a String>) {
        let Some(helper) = self.0.helper_mut() else { return };
        let path = env::var_os("PATH").unwrap_or_default();
        if helper.path.as_ref() != Some(&path) {
            helper.system.clear();
            for dir in env::split_paths(&path) {
                let Ok(entries) = fs::read_dir(dir) else { continue };
                for entry in entries.flatten() {
                    if is_executable(&entry.path()) {
                        helper.system.insert(entry.file_name().to_string_lossy().into_owned());
                    }
                }
            }
            helper.path = Some(path);
        }
        helper.commands = helper.system.clone();
        helper.commands.extend(BUILTINS.iter().map(|s| s.to_string()));
        helper.commands.extend(aliases.cloned());
    }

    pub fn history(&self) -> Vec<String> {
        self.0.history().iter().cloned().collect()
    }

    pub fn read(&mut self, prompt: &str) -> Input {
        match self.0.readline(prompt) {
            Ok(line) => {
                let _ = self.0.add_history_entry(line.as_str());
                if let Some(path) = config::history_path() {
                    if let Err(e) = self.0.save_history(&path) {
                        eprintln!("rusty-shell: history: {e}");
                    }
                }
                Input::Line(line)
            }
            Err(ReadlineError::Interrupted) => Input::Interrupted,
            Err(ReadlineError::Eof) => Input::End,
            Err(e) => { eprintln!("rusty-shell: {e}"); Input::End }
        }
    }
}
