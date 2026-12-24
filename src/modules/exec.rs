//! Runs the syntax tree.
use super::{alias::Aliases, expand::expand, glob, jobs::Jobs};
use super::lexer::{lex, ParseError, Token};
use super::parser::{parse, List, Node};
use std::env;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, PartialEq)]
enum Flow { Break, Continue }

pub struct Shell {
    pub status: i32,
    pub history: Vec<String>,
    pub jobs: Jobs,
    pub aliases: Aliases,
    flow: Option<Flow>,
    abort: bool,
}

fn assignment(word: &str) -> Option<(&str, &str)> {
    let (k, v) = word.split_once('=')?;
    let valid = k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    valid.then_some((k, v))
}

fn make_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fd = [0i32; 2];
    // SAFETY: fd points to a valid array of two i32.
    if unsafe { libc::pipe2(fd.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: pipe2 succeeded; both fds are new and owned only here.
    unsafe { Ok((OwnedFd::from_raw_fd(fd[0]), OwnedFd::from_raw_fd(fd[1]))) }
}

#[derive(Default)]
struct Cmdline {
    argv: Vec<String>,
    stdin: Option<OwnedFd>,
    stdout: Option<OwnedFd>,
    stderr: Option<OwnedFd>,
}

fn parse_command(token: &[Token], status: i32) -> Result<Cmdline, String> {
    let mut p = Cmdline::default();
    let mut it = token.iter();
    while let Some(t) = it.next() {
        match t {
            Token::Word(k) => {
                if let Some((word, wild)) = expand(k, status) {
                    p.argv.extend(glob::expand(&word, &wild));
                }
            }
            Token::Op("2>&1") => {
                let fd = match &p.stdout {
                    Some(f) => f.try_clone(),
                    None => io::stdout().as_fd().try_clone_to_owned(),
                };
                p.stderr = Some(fd.map_err(|e| e.to_string())?);
            }
            Token::Op(op) => {
                let name = match it.next() {
                    Some(Token::Word(k)) => expand(k, status).ok_or("empty file name")?.0,
                    _ => return Err(format!("missing file name after {op}")),
                };
                let append = op.ends_with(">>");
                let file = if *op == "<" {
                    File::open(&name)
                } else {
                    OpenOptions::new().write(true).create(true)
                        .append(append).truncate(!append).open(&name)
                };
                let fd = Some(OwnedFd::from(file.map_err(|e| format!("{name}: {e}"))?));
                match *op {
                    "<" => p.stdin = fd,
                    ">" | ">>" => p.stdout = fd,
                    _ => p.stderr = fd,
                }
            }
        }
    }
    Ok(p)
}

impl Shell {
    pub fn new() -> Self {
        Self { status: 0, history: Vec::new(), jobs: Jobs::new(), aliases: Aliases::default(), flow: None, abort: false }
    }

    /// Runs source text. Returns false if the input is not complete yet.
    pub fn run(&mut self, source: &str) -> bool {
        let tree = lex(source).and_then(|t| parse(self.apply_aliases(t)));
        match tree {
            Ok(list) => {
                self.abort = false;
                self.list(&list);
                self.flow = None;
            }
            Err(ParseError::Incomplete) => return false,
            Err(ParseError::Syntax(e)) => {
                eprintln!("rusty-shell: syntax error: {e}");
                self.status = 2;
            }
        }
        true
    }

    /// Runs a complete script; missing `fi`, `done`, or quotes are errors.
    pub fn script(&mut self, source: &str) {
        if !self.run(source) {
            eprintln!("rusty-shell: syntax error: unexpected end of file");
            self.status = 2;
        }
    }

    fn list(&mut self, list: &List) {
        for (node, background) in list {
            if self.abort || self.flow.is_some() { break; }
            self.node(node, *background);
        }
    }

    fn node(&mut self, node: &Node, background: bool) {
        match node {
            Node::Pipeline(parts) => self.status = self.pipeline(parts, background),
            Node::AndOr(left, op, right) => {
                self.node(left, false);
                if !self.abort && self.flow.is_none() && (self.status == 0) == (*op == "&&") {
                    self.node(right, background);
                }
            }
            Node::Not(inner) => {
                self.node(inner, false);
                self.status = i32::from(self.status == 0);
            }
            Node::If(branches, other) => {
                for (condition, body) in branches {
                    self.list(condition);
                    if self.abort { return; }
                    if self.status == 0 { return self.list(body); }
                }
                self.status = 0;
                self.list(other);
            }
            Node::Loop { until, condition, body } => {
                let mut last = 0;
                loop {
                    self.list(condition);
                    if self.abort || (self.status == 0) == *until { break; }
                    self.list(body);
                    last = self.status;
                    if self.flow.take() == Some(Flow::Break) || self.abort { break; }
                }
                if !self.abort { self.status = last; }
            }
            Node::For { name, words, body } => {
                let mut values = Vec::new();
                for raw in words {
                    if let Some((word, wild)) = expand(raw, self.status) {
                        values.extend(glob::expand(&word, &wild));
                    }
                }
                self.status = 0;
                for value in values {
                    // SAFETY: this shell is single-threaded.
                    unsafe { env::set_var(name, value) }
                    self.list(body);
                    if self.flow.take() == Some(Flow::Break) || self.abort { break; }
                }
            }
        }
    }

    fn builtin(&mut self, p: &Cmdline) -> Option<i32> {
        let a = &p.argv;
        if !["cd", "pwd", "exit", "export", "unset", "history",
            "alias", "unalias", "jobs", "fg", "bg", "break", "continue"].contains(&a[0].as_str()) {
            return None;
        }
        let mut out: Box<dyn Write> = match p.stdout.as_ref().and_then(|f| f.try_clone().ok()) {
            Some(f) => Box::new(File::from(f)),
            None => Box::new(io::stdout()),
        };
        let result: Result<(), String> = match a[0].as_str() {
            "cd" => {
                let target = match a.get(1).map(String::as_str) {
                    Some("-") => env::var("OLDPWD").unwrap_or_else(|_| ".".into()),
                    Some(d) => d.into(),
                    None => env::var("HOME").unwrap_or_else(|_| "/".into()),
                };
                let old = env::current_dir();
                env::set_current_dir(&target).map(|_| {
                    // SAFETY: this shell is single-threaded.
                    if let Ok(l) = old { unsafe { env::set_var("OLDPWD", l) } }
                    if let Ok(b) = env::current_dir() { unsafe { env::set_var("PWD", b) } }
                }).map_err(|e| format!("{target}: {e}"))
            }
            "pwd" => env::current_dir()
                .and_then(|d| writeln!(out, "{}", d.display()))
                .map_err(|e| e.to_string()),
            "exit" => std::process::exit(a.get(1).and_then(|s| s.parse().ok()).unwrap_or(self.status)),
            "export" => {
                for (k, v) in a[1..].iter().filter_map(|s| s.split_once('=')) {
                    // SAFETY: this shell is single-threaded.
                    if !k.is_empty() { unsafe { env::set_var(k, v) } }
                }
                Ok(())
            }
            "unset" => {
                for k in a[1..].iter().filter(|k| !k.is_empty() && !k.contains('=')) {
                    // SAFETY: this shell is single-threaded.
                    unsafe { env::remove_var(k) }
                }
                Ok(())
            }
            "break" => { self.flow = Some(Flow::Break); Ok(()) }
            "continue" => { self.flow = Some(Flow::Continue); Ok(()) }
            "alias" => self.aliases.alias(&a[1..], &mut out),
            "unalias" => self.aliases.unalias(&a[1..]),
            "jobs" => self.jobs.print(&mut out),
            "bg" => self.jobs.bg(a.get(1)),
            "fg" => match self.jobs.fg(a.get(1)) {
                Ok(code) => return Some(code),
                Err(e) => Err(e),
            },
            _ => self.history.iter().enumerate()
                .try_for_each(|(i, r)| writeln!(out, "{:5}  {r}", i + 1))
                .map_err(|e| e.to_string()),
        };
        Some(match result {
            Ok(()) => 0,
            Err(e) => { eprintln!("rusty-shell: {}: {e}", a[0]); 1 }
        })
    }

    fn pipeline(&mut self, parts: &[Vec<Token>], background: bool) -> i32 {
        let mut pids: Vec<i32> = Vec::new();
        let mut text: Vec<String> = Vec::new();
        let mut prev: Option<OwnedFd> = None;
        let mut status = 0;
        for (i, b) in parts.iter().enumerate() {
            let from_pipe = prev.take();
            let mut to_pipe = None;
            if i + 1 < parts.len() {
                match make_pipe() {
                    Ok((r, w)) => { prev = Some(r); to_pipe = Some(w); }
                    Err(e) => { eprintln!("rusty-shell: pipe: {e}"); status = 1; break; }
                }
            }
            let mut p = match parse_command(b, self.status) {
                Ok(p) => p,
                Err(e) => { eprintln!("rusty-shell: {e}"); status = 1; continue; }
            };
            // 2>&1 inside a pipeline must follow the pipe, not the terminal.
            if b.contains(&Token::Op("2>&1")) && p.stdout.is_none() {
                p.stderr = to_pipe.as_ref().and_then(|f| f.try_clone().ok()).or(p.stderr);
            }
            if p.argv.is_empty() { status = 0; continue; }
            if parts.len() == 1 && !background {
                if p.argv.iter().all(|a| assignment(a).is_some()) {
                    for (k, v) in p.argv.iter().filter_map(|a| assignment(a)) {
                        // SAFETY: this shell is single-threaded.
                        unsafe { env::set_var(k, v) }
                    }
                    return 0;
                }
                if let Some(s) = self.builtin(&p) { return s; }
            }
            let mut cmd = Command::new(&p.argv[0]);
            cmd.args(&p.argv[1..]);
            match p.stdin.or(from_pipe) {
                Some(f) => { cmd.stdin(f); }
                None if background && !self.jobs.interactive() => { cmd.stdin(Stdio::null()); }
                None => {}
            }
            if let Some(f) = p.stdout.or(to_pipe) { cmd.stdout(f); }
            if let Some(f) = p.stderr { cmd.stderr(f); }
            self.jobs.prepare(&mut cmd, pids.first().copied().unwrap_or(0), background);
            match cmd.spawn() {
                Ok(c) => {
                    status = 0;
                    pids.push(c.id() as i32);
                    text.push(p.argv.join(" "));
                }
                Err(e) => {
                    status = if e.kind() == io::ErrorKind::NotFound { 127 } else { 126 };
                    eprintln!("rusty-shell: {}: {e}", p.argv[0]);
                }
            }
        }
        drop(prev);
        let last_failure = status;
        let code = self.jobs.launch(pids, text.join(" | "), background);
        // Ctrl+C also stops the surrounding loop.
        if code == 130 && self.jobs.interactive() { self.abort = true; }
        if last_failure != 0 { last_failure } else { code }
    }

    /// Replaces aliased words in command position (not recursive).
    fn apply_aliases(&self, tokens: Vec<Token>) -> Vec<Token> {
        let mut result = Vec::new();
        let mut command = true;
        for t in tokens {
            let value = match &t {
                Token::Word(w) if command => self.aliases.get(w),
                _ => None,
            };
            command = match &t {
                Token::Op(o) => matches!(*o, ";" | "\n" | "&" | "&&" | "||" | "|"),
                Token::Word(w) => command && matches!(w.as_str(), "if" | "then" | "elif" | "else" | "while" | "until" | "do" | "!"),
            };
            match value.map(lex) {
                Some(Ok(replacement)) => result.extend(replacement),
                _ => result.push(t),
            }
        }
        result
    }
}
