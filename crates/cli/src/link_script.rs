//! Parser for the linker script commands used by the static ELF linker.

#[derive(Default)]
pub struct Script {
    pub entry: Option<String>,
    pub commands: Vec<Command>,
}

pub enum Command {
    Location(Address),
    Output {
        name: String,
        address: Option<Address>,
        patterns: Vec<String>,
        keep: Vec<String>,
    },
}

pub enum Address {
    Absolute(u64),
    Align(u64),
}

impl Address {
    pub fn resolve(&self, location: u64) -> Result<u64, String> {
        match *self {
            Self::Absolute(address) => Ok(address),
            Self::Align(alignment) => align(location, alignment),
        }
    }
}

pub fn align(value: u64, alignment: u64) -> Result<u64, String> {
    if !alignment.is_power_of_two() {
        return Err(format!("invalid alignment {alignment}"));
    }
    value
        .checked_add(value.wrapping_neg() & (alignment - 1))
        .ok_or_else(|| "address overflow".into())
}

pub fn parse(source: &str) -> Result<Script, String> {
    let mut input = Tokens::new(source)?;
    let mut script = Script::default();
    while let Some(token) = input.take() {
        match token {
            ";" => {}
            "ENTRY" => {
                input.expect("(")?;
                script.entry = Some(input.word()?.to_owned());
                input.expect(")")?;
            }
            "SECTIONS" => {
                input.expect("{")?;
                while input.peek() != Some("}") {
                    let name = input.word()?;
                    if name == "." {
                        input.expect("=")?;
                        script.commands.push(Command::Location(input.address()?));
                        input.expect(";")?;
                        continue;
                    }
                    let address = if input.peek() == Some(":") {
                        None
                    } else {
                        Some(input.address()?)
                    };
                    input.expect(":")?;
                    input.expect("{")?;
                    let mut patterns = Vec::new();
                    let mut roots = Vec::new();
                    while input.peek() != Some("}") {
                        let keep = input.peek() == Some("KEEP");
                        if keep {
                            input.expect("KEEP")?;
                            input.expect("(")?;
                        }
                        input.expect("*")?;
                        input.expect("(")?;
                        while input.peek() != Some(")") {
                            let pattern = input.word()?.to_owned();
                            if keep {
                                roots.push(pattern.clone());
                            }
                            patterns.push(pattern);
                        }
                        input.expect(")")?;
                        if keep {
                            input.expect(")")?;
                        }
                    }
                    input.expect("}")?;
                    if input.peek() == Some(";") {
                        input.take();
                    }
                    script.commands.push(Command::Output {
                        name: name.to_owned(),
                        address,
                        patterns,
                        keep: roots,
                    });
                }
                input.expect("}")?;
            }
            _ => return Err(format!("unsupported linker script command {token}")),
        }
    }
    Ok(script)
}

pub fn matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*').peekable();
    let mut remainder = name;
    let Some(prefix) = parts.next() else {
        return name.is_empty();
    };
    let Some(rest) = remainder.strip_prefix(prefix) else {
        return false;
    };
    remainder = rest;
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return remainder.ends_with(part);
        }
        let Some(index) = remainder.find(part) else {
            return false;
        };
        remainder = &remainder[index + part.len()..];
    }
    remainder.is_empty()
}

struct Tokens<'a> {
    source: &'a str,
}

impl<'a> Tokens<'a> {
    fn new(source: &'a str) -> Result<Self, String> {
        if source
            .rsplit("/*")
            .next()
            .is_some_and(|last| source.contains("/*") && !last.contains("*/"))
        {
            return Err("unterminated linker script comment".into());
        }
        Ok(Self { source })
    }

    fn take(&mut self) -> Option<&'a str> {
        self.source = self.source.trim_start();
        while let Some(comment) = self.source.strip_prefix("/*") {
            self.source = comment.split_once("*/")?.1.trim_start();
        }
        let first = self.source.chars().next()?;
        let punctuation = |c: char| "{}():=;,".contains(c);
        let end = if punctuation(first) {
            1
        } else {
            self.source
                .find(|c: char| c.is_whitespace() || punctuation(c))
                .unwrap_or(self.source.len())
        };
        let (token, rest) = self.source.split_at(end);
        self.source = rest;
        Some(token)
    }

    fn peek(&self) -> Option<&'a str> {
        Self {
            source: self.source,
        }
        .take()
    }

    fn expect(&mut self, expected: &str) -> Result<(), String> {
        match self.take() {
            Some(token) if token == expected => Ok(()),
            token => Err(format!(
                "expected {expected}, found {}",
                token.unwrap_or("end of script")
            )),
        }
    }

    fn word(&mut self) -> Result<&'a str, String> {
        self.take()
            .filter(|token| !"{}():=;,".contains(token))
            .ok_or_else(|| "expected a linker script name or address".into())
    }

    fn address(&mut self) -> Result<Address, String> {
        let token = self.word()?;
        if token == "ALIGN" {
            self.expect("(")?;
            let value = integer(self.word()?)?;
            self.expect(")")?;
            Ok(Address::Align(value))
        } else {
            Ok(Address::Absolute(integer(token)?))
        }
    }
}

pub fn integer(text: &str) -> Result<u64, String> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16)
    } else {
        text.parse()
    }
    .map_err(|_| format!("invalid address {text}"))
}
