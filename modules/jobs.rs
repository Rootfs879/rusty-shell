//! Job control: process groups, Ctrl+Z, `jobs`, `fg`, `bg`.
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::Command;

const SIGNALS: [i32; 5] = [libc::SIGINT, libc::SIGQUIT, libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU];

struct Job {
    id: usize,
    pgid: i32,
    pids: Vec<i32>,
    last: i32,
    text: String,
    stopped: bool,
    status: i32,
}

pub struct Jobs {
    list: Vec<Job>,
    /// Terminal settings of the shell; None when not interactive.
    mode: Option<libc::termios>,
}

impl Jobs {
    pub fn new() -> Self {
        // SAFETY: plain libc calls; termios is valid when zeroed.
        let mode = unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            (libc::isatty(0) == 1 && libc::tcgetattr(0, &mut t) == 0).then_some(t)
        };
        if mode.is_some() {
            for s in SIGNALS {
                // SAFETY: ignoring a signal installs no handler code.
                unsafe { libc::signal(s, libc::SIG_IGN) };
            }
        }
        Self { list: Vec::new(), mode }
    }

    pub fn interactive(&self) -> bool {
        self.mode.is_some()
    }

    pub fn prepare(&self, cmd: &mut Command, pgid: i32, background: bool) {
        if self.interactive() || background {
            cmd.process_group(pgid);
        }
        if self.interactive() {
            // SAFETY: signal() is async-signal-safe.
            unsafe {
                cmd.pre_exec(|| {
                    for s in SIGNALS {
                        libc::signal(s, libc::SIG_DFL);
                    }
                    Ok(())
                });
            }
        }
    }

    pub fn launch(&mut self, pids: Vec<i32>, text: String, background: bool) -> i32 {
        let (Some(&pgid), Some(&last)) = (pids.first(), pids.last()) else { return 0 };
        let id = self.list.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        let job = Job { id, pgid, pids, last, text, stopped: false, status: 0 };
        if background {
            eprintln!("[{id}] {pgid}");
            self.list.push(job);
            0
        } else {
            self.foreground(job)
        }
    }

    fn foreground(&mut self, mut job: Job) -> i32 {
        if self.interactive() {
            // SAFETY: hands the terminal to the job, then wakes it up.
            unsafe {
                libc::tcsetpgrp(0, job.pgid);
                libc::kill(-job.pgid, libc::SIGCONT);
            }
        }
        job.stopped = false;
        let mut stop_status = None;
        while let Some(&pid) = job.pids.first() {
            let mut st = 0;
            // SAFETY: st is a valid pointer.
            let r = unsafe { libc::waitpid(pid, &mut st, libc::WUNTRACED) };
            if r == pid && libc::WIFSTOPPED(st) {
                stop_status = Some(128 + libc::WSTOPSIG(st));
                break;
            }
            job.pids.remove(0);
            if r == job.last {
                job.status = exit_code(st);
            }
        }
        if let Some(mode) = &self.mode {
            // SAFETY: takes the terminal back and restores its settings.
            unsafe {
                libc::tcsetpgrp(0, libc::getpgrp());
                libc::tcsetattr(0, libc::TCSADRAIN, mode);
            }
        }
        match stop_status {
            Some(code) => {
                job.stopped = true;
                eprintln!("\n[{}] Stopped  {}", job.id, job.text);
                self.list.push(job);
                code
            }
            None => job.status,
        }
    }

    /// Collects state changes of background jobs without blocking.
    pub fn reap(&mut self) {
        for job in &mut self.list {
            let mut stopped = job.stopped;
            job.pids.retain(|&pid| {
                let mut st = 0;
                let flags = libc::WNOHANG | libc::WUNTRACED | libc::WCONTINUED;
                // SAFETY: st is a valid pointer.
                let r = unsafe { libc::waitpid(pid, &mut st, flags) };
                if r == 0 { return true; }
                if r < 0 { return false; }
                if libc::WIFSTOPPED(st) { stopped = true; return true; }
                if libc::WIFCONTINUED(st) { stopped = false; return true; }
                false
            });
            job.stopped = stopped;
            if job.pids.is_empty() {
                eprintln!("[{}] Done  {}", job.id, job.text);
            }
        }
        self.list.retain(|j| !j.pids.is_empty());
    }

    pub fn print(&mut self, out: &mut dyn Write) -> Result<(), String> {
        self.reap();
        for j in &self.list {
            let state = if j.stopped { "Stopped" } else { "Running" };
            writeln!(out, "[{}] {state}  {}", j.id, j.text).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Index of `%n` / `n`, or of the newest job.
    fn find(&self, arg: Option<&String>) -> Result<usize, String> {
        match arg {
            Some(a) => {
                let id = a.trim_start_matches('%').parse::<usize>().ok();
                self.list.iter().position(|j| Some(j.id) == id)
            }
            None => self.list.len().checked_sub(1),
        }
        .ok_or_else(|| "no such job".to_string())
    }

    pub fn fg(&mut self, arg: Option<&String>) -> Result<i32, String> {
        if !self.interactive() { return Err("no job control".into()); }
        let job = self.list.remove(self.find(arg)?);
        eprintln!("{}", job.text);
        Ok(self.foreground(job))
    }

    pub fn bg(&mut self, arg: Option<&String>) -> Result<(), String> {
        let i = self.find(arg)?;
        let job = &mut self.list[i];
        // SAFETY: sends SIGCONT to the job's process group.
        unsafe { libc::kill(-job.pgid, libc::SIGCONT) };
        job.stopped = false;
        eprintln!("[{}] {} &", job.id, job.text);
        Ok(())
    }
}

fn exit_code(st: i32) -> i32 {
    if libc::WIFSIGNALED(st) { 128 + libc::WTERMSIG(st) } else { libc::WEXITSTATUS(st) }
}
