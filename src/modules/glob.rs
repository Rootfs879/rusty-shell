//! Wildcard expansion for `*` and `?`.
use std::fs;

/// `active` holds the byte offsets of unquoted wildcards in `word`.
/// Returns the word unchanged when nothing matches.
pub fn expand(word: &str, active: &[usize]) -> Vec<String> {
    if active.is_empty() {
        return vec![word.to_string()];
    }
    let chars: Vec<(char, bool)> = word.char_indices().map(|(i, c)| (c, active.contains(&i))).collect();
    let mut paths = vec![String::new()];
    for (n, part) in chars.split(|(c, _)| *c == '/').enumerate() {
        let sep = if n > 0 { "/" } else { "" };
        let literal: String = part.iter().map(|p| p.0).collect();
        let mut next = Vec::new();
        for base in &paths {
            let prefix = format!("{base}{sep}");
            if !part.iter().any(|p| p.1) {
                next.push(prefix + &literal);
                continue;
            }
            let dir = if prefix.is_empty() { "." } else { prefix.as_str() };
            let Ok(entries) = fs::read_dir(dir) else { continue };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if (!name.starts_with('.') || literal.starts_with('.')) && matches(part, &name) {
                    next.push(format!("{prefix}{name}"));
                }
            }
        }
        paths = next;
    }
    paths.retain(|p| fs::symlink_metadata(p).is_ok());
    paths.sort();
    if paths.is_empty() { vec![word.to_string()] } else { paths }
}

fn matches(pattern: &[(char, bool)], name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(('*', true)) => { star = Some((p, n)); p += 1; }
            Some(&(c, wild)) if c == name[n] || (wild && c == '?') => { p += 1; n += 1; }
            _ => match star {
                Some((sp, sn)) => { p = sp + 1; n = sn + 1; star = Some((sp, n)); }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&x| x == ('*', true))
}
