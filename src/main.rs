//! Rusty Shell: a small Linux shell. All parts live in `modules/`.
mod modules;

use modules::{config, editor::{Input, LineEditor}, exec::Shell, login};
use std::env;
use std::io::{self, BufRead};

fn main() {
    let mut sh = Shell::new();
    let args: Vec<String> = env::args().collect();
    let options = login::parse_args(&args);
    if options.login {
        login::load_profile();
    }
    if let Some(command) = &options.command {
        sh.script(command);
        std::process::exit(sh.status);
    }
    if let Some(path) = &options.script {
        match std::fs::read_to_string(path) {
            Ok(text) => sh.script(&text),
            Err(e) => { eprintln!("rusty-shell: {path}: {e}"); sh.status = 127; }
        }
        std::process::exit(sh.status);
    }
    let mut editor: Option<LineEditor> = None;
    if sh.jobs.interactive() {
        match LineEditor::new() {
            Ok(e) => editor = Some(e),
            Err(e) => eprintln!("rusty-shell: line editor: {e}"),
        }
        sh.script(&config::startup_lines().join("\n"));
    }
    if let Some(e) = &editor {
        sh.history = e.history();
    }
    let mut buffer = String::new();
    loop {
        sh.jobs.reap();
        let line = match &mut editor {
            Some(e) => {
                e.refresh(sh.aliases.names());
                let dir = env::current_dir().map(|d| d.display().to_string()).unwrap_or_else(|_| "?".into());
                let prompt = if buffer.is_empty() { format!("rusty-shell:{dir}$ ") } else { "> ".into() };
                match e.read(&prompt) {
                    Input::Line(line) => line,
                    Input::Interrupted => { buffer.clear(); continue; }
                    Input::End => break,
                }
            }
            None => {
                let mut line = String::new();
                match io::stdin().lock().read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => line,
                }
            }
        };
        let line = line.trim_end_matches('\n');
        if !line.trim().is_empty() {
            sh.history.push(line.to_string());
        }
        buffer.push_str(line);
        buffer.push('\n');
        if sh.run(&buffer) {
            buffer.clear();
        }
    }
    if !buffer.is_empty() {
        sh.script(&buffer);
    }
    std::process::exit(sh.status);
}
