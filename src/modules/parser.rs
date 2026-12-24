//! Builds a syntax tree from tokens.
use super::lexer::{ParseError, Token};

pub type List = Vec<(Node, bool)>; // (command, run in background)

pub enum Node {
    Pipeline(Vec<Vec<Token>>),
    AndOr(Box<Node>, &'static str, Box<Node>),
    Not(Box<Node>),
    If(Vec<(List, List)>, List),
    Loop { until: bool, condition: List, body: List },
    For { name: String, words: Vec<String>, body: List },
}

const RESERVED: [&str; 7] = ["then", "elif", "else", "fi", "do", "done", "in"];

pub fn parse(tokens: Vec<Token>) -> Result<List, ParseError> {
    Parser { tokens, pos: 0 }.list(&[])
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Result<Token, ParseError> {
        let t = self.peek().cloned().ok_or(ParseError::Incomplete)?;
        self.pos += 1;
        Ok(t)
    }

    fn eat(&mut self, word: &str) -> bool {
        let found = matches!(self.peek(), Some(Token::Word(w)) if w == word);
        if found { self.pos += 1; }
        found
    }

    fn expect(&mut self, word: &str) -> Result<(), ParseError> {
        if self.eat(word) { return Ok(()); }
        self.next()?;
        Err(ParseError::Syntax(format!("expected '{word}'")))
    }

    fn newlines(&mut self) {
        while matches!(self.peek(), Some(Token::Op("\n"))) { self.pos += 1; }
    }

    /// Reads commands until one of the `end` keywords (or end of input if empty).
    fn list(&mut self, end: &[&str]) -> Result<List, ParseError> {
        let mut list = Vec::new();
        loop {
            self.newlines();
            match self.peek() {
                None if end.is_empty() => break,
                None => return Err(ParseError::Incomplete),
                Some(Token::Word(w)) if end.contains(&w.as_str()) => break,
                _ => {}
            }
            let node = self.and_or()?;
            let mut background = false;
            match self.peek() {
                Some(Token::Op(o @ (";" | "&" | "\n"))) => {
                    background = *o == "&";
                    self.pos += 1;
                }
                None => {}
                _ => return Err(ParseError::Syntax("unexpected token".into())),
            }
            list.push((node, background));
        }
        if !end.is_empty() && list.is_empty() {
            return Err(ParseError::Syntax("empty block".into()));
        }
        Ok(list)
    }

    fn and_or(&mut self) -> Result<Node, ParseError> {
        let mut node = self.command()?;
        while let Some(&Token::Op(op @ ("&&" | "||"))) = self.peek() {
            self.pos += 1;
            self.newlines();
            node = Node::AndOr(Box::new(node), op, Box::new(self.command()?));
        }
        Ok(node)
    }

    fn command(&mut self) -> Result<Node, ParseError> {
        if self.peek().is_none() { return Err(ParseError::Incomplete); }
        if self.eat("!") {
            Ok(Node::Not(Box::new(self.command()?)))
        } else if self.eat("if") {
            let mut branches = Vec::new();
            loop {
                let condition = self.list(&["then"])?;
                self.expect("then")?;
                branches.push((condition, self.list(&["elif", "else", "fi"])?));
                if !self.eat("elif") { break; }
            }
            let other = if self.eat("else") { self.list(&["fi"])? } else { Vec::new() };
            self.expect("fi")?;
            Ok(Node::If(branches, other))
        } else if matches!(self.peek(), Some(Token::Word(w)) if w == "while" || w == "until") {
            let until = !self.eat("while");
            if until { self.pos += 1; }
            let condition = self.list(&["do"])?;
            Ok(Node::Loop { until, condition, body: self.body()? })
        } else if self.eat("for") {
            let Token::Word(name) = self.next()? else {
                return Err(ParseError::Syntax("expected a variable name".into()));
            };
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(ParseError::Syntax("bad variable name".into()));
            }
            self.newlines();
            self.expect("in")?;
            let mut words = Vec::new();
            loop {
                match self.next()? {
                    Token::Word(w) => words.push(w),
                    Token::Op(";" | "\n") => break,
                    _ => return Err(ParseError::Syntax("bad 'for' list".into())),
                }
            }
            self.newlines();
            Ok(Node::For { name, words, body: self.body()? })
        } else {
            self.pipeline()
        }
    }

    fn body(&mut self) -> Result<List, ParseError> {
        self.expect("do")?;
        let body = self.list(&["done"])?;
        self.expect("done")?;
        Ok(body)
    }

    fn pipeline(&mut self) -> Result<Node, ParseError> {
        if let Some(Token::Word(w)) = self.peek() {
            if RESERVED.contains(&w.as_str()) {
                return Err(ParseError::Syntax(format!("unexpected '{w}'")));
            }
        }
        let mut parts = vec![Vec::new()];
        while let Some(t) = self.peek().cloned() {
            match t {
                Token::Op(";" | "&" | "&&" | "||" | "\n") => break,
                Token::Op("|") => {
                    self.pos += 1;
                    self.newlines();
                    if self.peek().is_none() { return Err(ParseError::Incomplete); }
                    parts.push(Vec::new());
                }
                t => {
                    self.pos += 1;
                    if let Some(part) = parts.last_mut() { part.push(t); }
                }
            }
        }
        if parts.iter().any(Vec::is_empty) {
            return Err(ParseError::Syntax("missing command".into()));
        }
        Ok(Node::Pipeline(parts))
    }
}
