//! Splits source text into words and operators.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Word(String), // still raw (quotes included), expanded at execution time
    Op(&'static str),
}

pub enum ParseError {
    /// More input is needed (open quote, `if` without `fi`, ...).
    Incomplete,
    Syntax(String),
}

pub fn lex(line: &str) -> Result<Vec<Token>, ParseError> {
    let mut result = Vec::new();
    let mut word = String::new();
    let mut it = line.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = it.next() {
        if let Some(q) = quote {
            word.push(c);
            if c == q {
                quote = None;
            } else if c == '\\' && q == '"' {
                word.extend(it.next());
            }
            continue;
        }
        let op = match c {
            '\'' | '"' => { quote = Some(c); word.push(c); continue; }
            '\\' => {
                if it.next_if_eq(&'\n').is_some() {
                    if it.peek().is_none() { return Err(ParseError::Incomplete); }
                } else {
                    word.push(c);
                    word.extend(it.next());
                }
                continue;
            }
            '#' if word.is_empty() => { while it.next_if(|c| *c != '\n').is_some() {} continue; }
            '\n' => "\n",
            ' ' | '\t' => "",
            ';' => ";",
            '|' => if it.next_if_eq(&'|').is_some() { "||" } else { "|" },
            '&' => if it.next_if_eq(&'&').is_some() { "&&" } else { "&" },
            '<' => "<",
            '>' => {
                let is_stderr = word == "2";
                if is_stderr { word.clear(); }
                if it.next_if_eq(&'>').is_some() {
                    if is_stderr { "2>>" } else { ">>" }
                } else if is_stderr && it.next_if_eq(&'&').is_some() {
                    if it.next() != Some('1') { return Err(ParseError::Syntax("only 2>&1 is supported".into())); }
                    "2>&1"
                } else if is_stderr { "2>" } else { ">" }
            }
            _ => { word.push(c); continue; }
        };
        if !word.is_empty() { result.push(Token::Word(std::mem::take(&mut word))); }
        if !op.is_empty() { result.push(Token::Op(op)); }
    }
    if quote.is_some() { return Err(ParseError::Incomplete); }
    if !word.is_empty() { result.push(Token::Word(word)); }
    Ok(result)
}

