//! Command-line options and login-shell setup.
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::{env, process::Command};

#[derive(Default)]
pub struct Options {
    pub login: bool,
    pub command: Option<String>,
    pub script: Option<String>,
}

pub fn parse_args(args: &[String]) -> Options {
    // A leading '-' in argv[0] marks a login shell.
    let mut o = Options { login: args.first().is_some_and(|a| a.starts_with('-')), ..Default::default() };
    let mut wants_command = false;
    for arg in args.iter().skip(1) {
        if arg == "--login" {
            o.login = true;
        } else if let Some(flags) = arg.strip_prefix('-').filter(|f| !f.is_empty()) {
            o.login |= flags.contains('l');
            wants_command |= flags.contains('c');
        } else {
            if wants_command {
                o.command = Some(arg.clone());
            } else {
                o.script = Some(arg.clone());
            }
            break;
        }
    }
    o
}

/// Imports the variables set by /etc/profile and ~/.profile, using /bin/sh.
pub fn load_profile() {
    let script = r#"[ -r /etc/profile ] && . /etc/profile >/dev/null 2>&1
[ -r "$HOME/.profile" ] && . "$HOME/.profile" >/dev/null 2>&1
env -0"#;
    match Command::new("/bin/sh").args(["-c", script]).output() {
        Ok(out) if out.status.success() => {
            for entry in out.stdout.split(|&b| b == 0) {
                let Some(i) = entry.iter().position(|&b| b == b'=') else { continue };
                let (key, value) = (&entry[..i], &entry[i + 1..]);
                if !key.is_empty() && key != b"_" {
                    // SAFETY: this shell is single-threaded.
                    unsafe { env::set_var(OsStr::from_bytes(key), OsStr::from_bytes(value)) }
                }
            }
        }
        _ => eprintln!("rusty-shell: could not load profile"),
    }
    if let Ok(exe) = env::current_exe() {
        // SAFETY: this shell is single-threaded.
        unsafe { env::set_var("SHELL", exe) }
    }
}
