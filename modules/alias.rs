//! `alias` and `unalias`.
use std::collections::BTreeMap;
use std::io::Write;

#[derive(Default)]
pub struct Aliases(BTreeMap<String, String>);

impl Aliases {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    pub fn alias(&mut self, args: &[String], out: &mut dyn Write) -> Result<(), String> {
        if args.is_empty() {
            for (k, v) in &self.0 {
                writeln!(out, "alias {k}='{v}'").map_err(|e| e.to_string())?;
            }
        }
        for arg in args {
            let (k, v) = arg.split_once('=').ok_or("usage: alias name='command'")?;
            self.0.insert(k.to_string(), v.to_string());
        }
        Ok(())
    }

    pub fn unalias(&mut self, args: &[String]) -> Result<(), String> {
        for name in args {
            self.0.remove(name).ok_or(format!("{name}: not found"))?;
        }
        Ok(())
    }
}
