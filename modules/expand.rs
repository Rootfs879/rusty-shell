use std::env;
use std::iter::Peekable;
use std::str::Chars;

fn variable(it: &mut Peekable<Chars>, status: i32) -> String {
    if it.next_if_eq(&'?').is_some() { return status.to_string(); }
    if it.next_if_eq(&'$').is_some() { return std::process::id().to_string(); }
    let braced = it.next_if_eq(&'{').is_some();
    let mut name = String::new();
    while let Some(c) = it.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') { name.push(c); }
    if braced { it.next_if_eq(&'}'); }
    if name.is_empty() { return "$".into(); }
    env::var(name).unwrap_or_default()
}

/// Expands ~ and $VAR and removes quotes. None = empty unquoted word.
pub fn expand(raw: &str, status: i32) -> Option<(String, Vec<usize>)> {
    let mut wild = Vec::new();
    let mut s = String::new();
    let mut quoted = false;
    let mut quote: Option<char> = None;
    let mut it = raw.chars().peekable();
    if raw == "~" || raw.starts_with("~/") {
        it.next();
        s = env::var("HOME").unwrap_or_default();
    }
    while let Some(c) = it.next() {
        match (quote, c) {
            (None, '\'' | '"') => { quote = Some(c); quoted = true; }
            (Some(q), c) if c == q => quote = None,
            (None, '\\') => s.extend(it.next()),
            (Some('"'), '\\') => match it.next_if(|c| "\"\\$`".contains(*c)) {
                Some(n) => s.push(n),
                None => s.push('\\'),
            },
            (None | Some('"'), '$') => s.push_str(&variable(&mut it, status)),
            _ => {
                if quote.is_none() && (c == '*' || c == '?') { wild.push(s.len()); }
                s.push(c);
            }
        }
    }
    (quoted || !s.is_empty()).then_some((s, wild))
}

