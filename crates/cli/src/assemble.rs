use std::{collections::HashMap, fmt};

use oscraft_object::relocatable::{Contents, Object, Relocation, Section, Symbol};

type Result<T = ()> = std::result::Result<T, String>;
type Location = (usize, usize);

#[derive(Debug)]
pub struct Diagnostic {
    location: Location,
    message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "{}:{}: {}",
            self.location.0, self.location.1, self.message
        )
    }
}

#[derive(Default)]
struct Expression {
    terms: Vec<(i128, Term)>,
}

enum Term {
    Number(i128),
    Symbol(usize),
    Here,
}

struct Fixup {
    location: Location,
    section: usize,
    offset: u64,
    here: u64,
    expression: Expression,
    kind: FixupKind,
}

enum FixupKind {
    Absolute(u8),
    Signed32,
    Relative(u32),
    Size(usize),
}

struct Assembler {
    object: Object,
    sections: HashMap<String, usize>,
    symbols: HashMap<String, usize>,
    fixups: Vec<Fixup>,
    current: usize,
    location: Location,
}

pub fn assemble(source: &str) -> std::result::Result<Vec<u8>, Diagnostic> {
    let mut assembler = Assembler {
        object: Object::default(),
        sections: HashMap::new(),
        symbols: HashMap::new(),
        fixups: Vec::new(),
        current: 0,
        location: (1, 1),
    };
    for (name, flags, nobits) in [(".text", 6, false), (".data", 3, false), (".bss", 3, true)] {
        assembler
            .select_section(name, flags, nobits)
            .expect("default section");
    }
    assembler.current = 0;
    for (line, source) in source.lines().enumerate() {
        let source = without_comment(source);
        let statement = source.trim_start();
        assembler.location = (line + 1, source.len() - statement.len() + 1);
        assembler
            .statement(statement.trim_end())
            .map_err(|message| assembler.error(message))?;
    }
    for fixup in std::mem::take(&mut assembler.fixups) {
        assembler.location = fixup.location;
        assembler
            .resolve(fixup)
            .map_err(|message| assembler.error(message))?;
    }
    for symbol in &mut assembler.object.symbols {
        if symbol.section.is_none() {
            symbol.global = true;
        }
    }
    assembler
        .object
        .write()
        .map_err(|message| assembler.error(message.into()))
}

impl Assembler {
    fn error(&self, message: String) -> Diagnostic {
        Diagnostic {
            location: self.location,
            message,
        }
    }

    fn statement(&mut self, mut statement: &str) -> Result {
        while let Some((label, rest)) = statement.split_once(':') {
            let label = label.trim_end();
            if !identifier(label) {
                break;
            }
            let id = self.symbol(label)?;
            let value = self.position();
            let symbol = &mut self.object.symbols[id];
            if symbol.section.replace(self.current).is_some() {
                return Err(format!("duplicate label {label}"));
            }
            symbol.value = value;
            self.location.1 += statement.len() - rest.trim_start().len();
            statement = rest.trim_start();
        }
        if statement.is_empty() {
            return Ok(());
        }
        let (word, args) = statement
            .split_once(char::is_whitespace)
            .unwrap_or((statement, ""));
        if word.starts_with('.') {
            self.directive(word, args.trim())
        } else {
            self.instruction(&word.to_ascii_lowercase(), args.trim())
        }
    }

    fn directive(&mut self, name: &str, args: &str) -> Result {
        let fields: Vec<_> = if args.is_empty() {
            Vec::new()
        } else {
            args.split(',').map(str::trim).collect()
        };
        match (name, fields.as_slice()) {
            (".intel_syntax", ["noprefix"]) => Ok(()),
            (".text", []) => self.select_section(".text", 6, false),
            (".data", []) => self.select_section(".data", 3, false),
            (".bss", []) => self.select_section(".bss", 3, true),
            (".section", [name]) => {
                if let Some(&section) = self.sections.get(*name) {
                    self.current = section;
                    return Ok(());
                }
                let (flags, nobits) = match *name {
                    ".text" => (6, false),
                    ".data" => (3, false),
                    ".bss" => (3, true),
                    ".rodata" => (2, false),
                    _ => (0, false),
                };
                self.select_section(name, flags, nobits)
            }
            (".section", [name, flags] | [name, flags, _]) => {
                let flags = flags
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .ok_or("expected quoted section flags")?;
                let mut mask = 0;
                for flag in flags.chars() {
                    mask |= match flag {
                        'w' => 1,
                        'a' => 2,
                        'x' => 4,
                        'T' => 0x400,
                        _ => return Err(format!("unsupported section flag {flag}")),
                    };
                }
                let nobits = match fields.get(2).copied() {
                    None => *name == ".bss",
                    Some("@progbits") => false,
                    Some("@nobits") => true,
                    _ => return Err("unsupported section type".into()),
                };
                self.select_section(name, mask, nobits)
            }
            (".globl" | ".global" | ".extern", [_, ..]) => {
                for name in fields {
                    let id = self.symbol(name)?;
                    self.object.symbols[id].global = true;
                }
                Ok(())
            }
            (".type", [name, kind]) => {
                let id = self.symbol(name)?;
                self.object.symbols[id].kind = match *kind {
                    "@notype" => 0,
                    "@object" => 1,
                    "@function" => 2,
                    _ => return Err("unsupported symbol type".into()),
                };
                Ok(())
            }
            (".size", [name, value]) => {
                let id = self.symbol(name)?;
                self.fix(value, FixupKind::Size(id), self.position(), self.position())
            }
            (".byte" | ".word" | ".short" | ".long" | ".int" | ".quad", [_, ..]) => {
                let width = match name {
                    ".byte" => 1,
                    ".word" | ".short" => 2,
                    ".quad" => 8,
                    _ => 4,
                };
                for field in fields {
                    let offset = self.position();
                    self.fill(u64::from(width), 0)?;
                    self.fix(field, FixupKind::Absolute(width), offset, offset)?;
                }
                Ok(())
            }
            (".skip" | ".space" | ".zero", [count] | [count, _]) => {
                let count = unsigned(count)?;
                let fill = byte_argument(fields.get(1).copied())?;
                self.fill(count, fill)
            }
            (".align" | ".balign" | ".p2align", [alignment] | [alignment, _]) => {
                let mut alignment = unsigned(alignment)?;
                if name == ".p2align" {
                    alignment = 1u64
                        .checked_shl(
                            u32::try_from(alignment).map_err(|_| "alignment is too large")?,
                        )
                        .ok_or("alignment is too large")?;
                }
                if !alignment.is_power_of_two() || alignment > 1 << 20 {
                    return Err("expected a power-of-two alignment up to 1048576".into());
                }
                let padding = self.position().wrapping_neg() & (alignment - 1);
                let section = &mut self.object.sections[self.current];
                section.alignment = section.alignment.max(alignment);
                if fields.len() == 1
                    && section.flags & 4 != 0
                    && matches!(section.contents, Contents::Bytes(_))
                {
                    self.nops(padding)
                } else {
                    self.fill(padding, byte_argument(fields.get(1).copied())?)
                }
            }
            _ => Err(format!("unsupported directive or operands: {name}")),
        }
    }

    fn instruction(&mut self, word: &str, args: &str) -> Result {
        if matches!(
            self.object.sections[self.current].contents,
            Contents::ZeroFill(_)
        ) {
            return Err("instructions require a file-backed section".into());
        }
        let (first, second) = args
            .split_once(',')
            .map_or((args, None), |(a, b)| (a.trim(), Some(b.trim())));
        if args.is_empty() {
            return self.emit(match word {
                "nop" => &[0x90],
                "int3" => &[0xcc],
                "endbr64" => &[0xf3, 0x0f, 0x1e, 0xfa],
                "lodsb" => &[0xac],
                "ret" => &[0xc3],
                "syscall" => &[0x0f, 0x05],
                "sysretq" => &[0x48, 0x0f, 0x07],
                "iretq" => &[0x48, 0xcf],
                "ud2" => &[0x0f, 0x0b],
                "hlt" => &[0xf4],
                "cli" => &[0xfa],
                "sti" => &[0xfb],
                "cld" => &[0xfc],
                "leave" => &[0xc9],
                "swapgs" => &[0x0f, 0x01, 0xf8],
                _ => return Err(format!("unsupported instruction or operands: {word}")),
            });
        }
        match (word, register(first), second) {
            ("push" | "pop", Some(reg), None) if reg.wide => {
                self.rex(false, 0, reg.id)?;
                self.emit(&[if word == "push" { 0x50 } else { 0x58 } | (reg.id & 7)])
            }
            ("call" | "jmp", Some(reg), None) if reg.wide => {
                self.rex(false, 0, reg.id)?;
                self.emit(&[
                    0xff,
                    (if word == "call" { 0xd0 } else { 0xe0 }) | (reg.id & 7),
                ])
            }
            ("call" | "jmp", None, None) => {
                let here = self.position();
                self.emit(&[if word == "call" { 0xe8 } else { 0xe9 }])?;
                self.relative(first, here, 4)
            }
            (word, None, None) if let Some(condition) = crate::disasm::condition(word) => {
                let here = self.position();
                self.emit(&[0x0f, 0x80 | condition])?;
                self.relative(first, here, 4)
            }
            ("out", _, Some(src)) if first.eq_ignore_ascii_case("dx") => {
                match src.to_ascii_lowercase().as_str() {
                    "al" => self.emit(&[0xee]),
                    "eax" => self.emit(&[0xef]),
                    _ => Err("expected al or eax as out source".into()),
                }
            }
            ("lea", Some(dst), Some(address)) => self.memory(0x8d, dst, address),
            ("mov", Some(dst), Some(address)) if address.contains('[') => {
                self.memory(0x8b, dst, address)
            }
            ("mov", None, Some(src)) if first.contains('[') => {
                let src = register(src).ok_or("memory stores require a register operand")?;
                self.memory(0x89, src, first)
            }
            (
                "mov" | "movabs" | "xor" | "and" | "or" | "add" | "sub" | "cmp" | "test",
                Some(dst),
                Some(src),
            ) => {
                if let Some(src) = register(src) {
                    if src.wide != dst.wide || word == "movabs" {
                        return Err("invalid register combination".into());
                    }
                    let opcode = match word {
                        "mov" => 0x89,
                        "xor" => 0x31,
                        "and" => 0x21,
                        "or" => 0x09,
                        "add" => 0x01,
                        "sub" => 0x29,
                        "cmp" => 0x39,
                        "test" => 0x85,
                        _ => unreachable!(),
                    };
                    self.rex(dst.wide, src.id, dst.id)?;
                    self.emit(&[opcode, 0xc0 | ((src.id & 7) << 3) | (dst.id & 7)])
                } else {
                    self.immediate(word, dst, src)
                }
            }
            _ => Err(format!("unsupported instruction or operands: {word}")),
        }
    }

    fn memory(&mut self, opcode: u8, register: Register, address: &str) -> Result {
        let (prefix, address) = address
            .split_once('[')
            .ok_or("expected a bracketed address")?;
        let prefix = prefix.trim();
        if !prefix.is_empty()
            && !prefix.eq_ignore_ascii_case(if register.wide {
                "qword ptr"
            } else {
                "dword ptr"
            })
        {
            return Err("memory width must match the register operand".into());
        }
        let address = address
            .strip_suffix(']')
            .ok_or("expected a closing bracket")?
            .trim();
        let end = address.find(['+', '-']).unwrap_or(address.len());
        let base = address[..end].trim_end();
        let displacement = address[end..].trim();
        if base.eq_ignore_ascii_case("rip") {
            let here = self.position();
            self.rex(register.wide, register.id, 0)?;
            self.emit(&[opcode, ((register.id & 7) << 3) | 5])?;
            let expression = self.expression(if displacement.is_empty() {
                "0"
            } else {
                displacement
            })?;
            if let Some(value) = constant(&expression)? {
                return self.emit(
                    &i32::try_from(value)
                        .map_err(|_| "RIP displacement is out of range")?
                        .to_le_bytes(),
                );
            }
            let offset = self.position();
            self.fill(4, 0)?;
            self.add_fixup(expression, FixupKind::Relative(2), offset, here);
            return Ok(());
        }
        let base = self::register(base)
            .filter(|base| base.wide)
            .ok_or("expected a 64-bit base register or rip")?;
        let displacement = if displacement.is_empty() {
            0
        } else {
            let expression = self.expression(displacement)?;
            let value =
                constant(&expression)?.ok_or("base register displacement must be constant")?;
            i32::try_from(value).map_err(|_| "memory displacement is out of range")?
        };
        let rm = base.id & 7;
        let mode = if displacement == 0 && rm != 5 {
            0
        } else if i8::try_from(displacement).is_ok() {
            1
        } else {
            2
        };
        self.rex(register.wide, register.id, base.id)?;
        self.emit(&[opcode, (mode << 6) | ((register.id & 7) << 3) | rm])?;
        if rm == 4 {
            self.emit(&[0x24])?; // SIB with no index and rsp/r12 as the base.
        }
        match mode {
            0 => Ok(()),
            1 => self.emit(&[displacement as u8]),
            _ => self.emit(&displacement.to_le_bytes()),
        }
    }

    fn immediate(&mut self, word: &str, reg: Register, operand: &str) -> Result {
        let here = self.position();
        const OFFSET: &str = "OFFSET FLAT:";
        let explicit_offset = operand
            .get(..OFFSET.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(OFFSET));
        let expression = self.expression(if explicit_offset {
            operand[OFFSET.len()..].trim()
        } else {
            operand
        })?;
        let constant = constant(&expression)?;
        if word == "mov" && constant.is_none() && (!explicit_offset || reg.wide) {
            if explicit_offset {
                self.rex(true, 0, reg.id)?;
                self.emit(&[0xc7, 0xc0 | (reg.id & 7)])?;
            } else {
                // A bare Intel symbol denotes a memory operand with an absolute disp32.
                self.rex(reg.wide, reg.id, 0)?;
                self.emit(&[0x8b, ((reg.id & 7) << 3) | 4, 0x25])?;
            }
            let offset = self.position();
            self.fill(4, 0)?;
            self.add_fixup(expression, FixupKind::Signed32, offset, here);
            return Ok(());
        }
        if word == "movabs" && !explicit_offset && constant.is_none() {
            return Err("use OFFSET FLAT: for a symbolic movabs immediate".into());
        }
        let width = match word {
            "mov" | "movabs" => {
                if word == "movabs" && !reg.wide {
                    return Err("movabs requires a 64-bit register".into());
                }
                self.rex(reg.wide, 0, reg.id)?;
                if word == "mov" && reg.wide && constant.is_some_and(|n| i32::try_from(n).is_ok()) {
                    self.emit(&[0xc7, 0xc0 | (reg.id & 7)])?;
                    4
                } else {
                    self.emit(&[0xb8 | (reg.id & 7)])?;
                    if reg.wide { 8 } else { 4 }
                }
            }
            _ => {
                let value = constant.ok_or("arithmetic immediate must be constant")?;
                let group = match word {
                    "add" => 0,
                    "or" => 1,
                    "and" => 4,
                    "sub" => 5,
                    "xor" => 6,
                    "cmp" => 7,
                    "test" => 0,
                    _ => unreachable!(),
                };
                let short = word != "test" && i8::try_from(value).is_ok();
                if reg.wide && i32::try_from(value).is_err() {
                    return Err("immediate must fit in signed 32 bits".into());
                }
                self.rex(reg.wide, 0, reg.id)?;
                if reg.id == 0 && !short {
                    self.emit(&[if word == "test" {
                        0xa9
                    } else {
                        0x05 | (group << 3)
                    }])?;
                } else {
                    let opcode = if word == "test" {
                        0xf7
                    } else if short {
                        0x83
                    } else {
                        0x81
                    };
                    self.emit(&[opcode, 0xc0 | (group << 3) | (reg.id & 7)])?;
                }
                if short { 1 } else { 4 }
            }
        };
        let offset = self.position();
        self.fill(u64::from(width), 0)?;
        self.add_fixup(expression, FixupKind::Absolute(width), offset, here);
        Ok(())
    }

    fn relative(&mut self, name: &str, here: u64, kind: u32) -> Result {
        let offset = self.position();
        self.fill(4, 0)?;
        self.fix(name, FixupKind::Relative(kind), offset, here)
    }

    fn rex(&mut self, wide: bool, reg: u8, rm: u8) -> Result {
        let prefix = 0x40 | (u8::from(wide) << 3) | ((reg >> 3) << 2) | (rm >> 3);
        if prefix != 0x40 {
            self.emit(&[prefix])?;
        }
        Ok(())
    }

    fn nops(&mut self, mut count: u64) -> Result {
        const NOPS: &[&[u8]] = &[
            &[],
            &[0x90],
            &[0x66, 0x90],
            &[0x0f, 0x1f, 0x00],
            &[0x0f, 0x1f, 0x40, 0x00],
            &[0x0f, 0x1f, 0x44, 0x00, 0x00],
            &[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00],
            &[0x0f, 0x1f, 0x80, 0, 0, 0, 0],
            &[0x0f, 0x1f, 0x84, 0, 0, 0, 0, 0],
            &[0x66, 0x0f, 0x1f, 0x84, 0, 0, 0, 0, 0],
        ];
        while count > 0 {
            let width = count.min(9);
            self.emit(NOPS[width as usize])?;
            count -= width;
        }
        Ok(())
    }

    fn select_section(&mut self, name: &str, flags: u64, nobits: bool) -> Result {
        if name.is_empty()
            || !name.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'$' | b'-')
            })
            || matches!(name, ".symtab" | ".strtab" | ".shstrtab")
            || name.starts_with(".rela")
        {
            return Err(format!("invalid section name {name}"));
        }
        if let Some(&index) = self.sections.get(name) {
            let section = &self.object.sections[index];
            if section.flags != flags || matches!(section.contents, Contents::ZeroFill(_)) != nobits
            {
                return Err(format!("conflicting attributes for section {name}"));
            }
            self.current = index;
        } else {
            self.current = self.object.sections.len();
            self.sections.insert(name.into(), self.current);
            self.object.sections.push(Section {
                name: name.into(),
                flags,
                alignment: 1,
                contents: if nobits {
                    Contents::ZeroFill(0)
                } else {
                    Contents::Bytes(Vec::new())
                },
                relocations: Vec::new(),
            });
        }
        Ok(())
    }

    fn position(&self) -> u64 {
        self.object.sections[self.current].contents.len()
    }

    fn emit(&mut self, bytes: &[u8]) -> Result {
        let Contents::Bytes(contents) = &mut self.object.sections[self.current].contents else {
            return Err("cannot emit instruction bytes in a NOBITS section".into());
        };
        contents.extend(bytes);
        Ok(())
    }

    fn fill(&mut self, count: u64, fill: u8) -> Result {
        match &mut self.object.sections[self.current].contents {
            Contents::Bytes(bytes) => {
                let count = usize::try_from(count).map_err(|_| "section is too large")?;
                bytes
                    .try_reserve(count)
                    .map_err(|_| "section is too large")?;
                bytes.resize(bytes.len() + count, fill);
            }
            Contents::ZeroFill(size) if fill == 0 => {
                *size = size.checked_add(count).ok_or("section is too large")?;
            }
            Contents::ZeroFill(_) => return Err("NOBITS sections require zero fill".into()),
        }
        Ok(())
    }

    fn symbol(&mut self, name: &str) -> Result<usize> {
        if !identifier(name) || name == "." {
            return Err(format!("invalid symbol name {name}"));
        }
        Ok(*self.symbols.entry(name.into()).or_insert_with(|| {
            let index = self.object.symbols.len();
            self.object.symbols.push(Symbol {
                name: name.into(),
                section: None,
                global: false,
                weak: false,
                absolute: false,
                common: false,
                kind: 0,
                value: 0,
                size: 0,
            });
            index
        }))
    }

    fn expression(&mut self, mut text: &str) -> Result<Expression> {
        let mut expression = Expression::default();
        let mut sign = 1;
        text = text.trim();
        if let Some(rest) = text.strip_prefix('-') {
            sign = -1;
            text = rest.trim_start();
        } else if let Some(rest) = text.strip_prefix('+') {
            text = rest.trim_start();
        }
        loop {
            let end = text.find(['+', '-']).unwrap_or(text.len());
            let operand = text[..end].trim();
            if operand.is_empty() {
                return Err("expected an expression term".into());
            }
            let term = if operand == "." {
                Term::Here
            } else if let Some(value) = number(operand) {
                Term::Number(value)
            } else {
                Term::Symbol(self.symbol(operand)?)
            };
            expression.terms.push((sign, term));
            if end == text.len() {
                break;
            }
            sign = if text.as_bytes()[end] == b'-' { -1 } else { 1 };
            text = text[end + 1..].trim_start();
        }
        Ok(expression)
    }

    fn fix(&mut self, text: &str, kind: FixupKind, offset: u64, here: u64) -> Result {
        let expression = self.expression(text)?;
        self.add_fixup(expression, kind, offset, here);
        Ok(())
    }

    fn add_fixup(&mut self, expression: Expression, kind: FixupKind, offset: u64, here: u64) {
        self.fixups.push(Fixup {
            location: self.location,
            section: self.current,
            offset,
            here,
            expression,
            kind,
        });
    }

    fn resolve(&mut self, fixup: Fixup) -> Result {
        let mut value = 0i128;
        let mut references = Vec::new();
        for (sign, term) in fixup.expression.terms {
            match term {
                Term::Number(number) => add(&mut value, sign, number)?,
                Term::Here => references.push((sign, None, Some(fixup.section), fixup.here)),
                Term::Symbol(id) => {
                    let symbol = &self.object.symbols[id];
                    references.push((sign, Some(id), symbol.section, symbol.value));
                }
            }
        }
        if let [left, right] = references.as_slice()
            && left.0 != right.0
            && left.2.is_some()
            && left.2 == right.2
        {
            add(&mut value, left.0, i128::from(left.3))?;
            add(&mut value, right.0, i128::from(right.3))?;
            references.clear();
        }
        if let FixupKind::Size(id) = fixup.kind {
            if !references.is_empty() {
                return Err("symbol size must be an absolute expression".into());
            }
            self.object.symbols[id].size =
                u64::try_from(value).map_err(|_| "invalid symbol size")?;
            return Ok(());
        }

        let section = &mut self.object.sections[fixup.section];
        let width = match fixup.kind {
            FixupKind::Absolute(width) => width,
            _ => 4,
        };
        if let [(1, id, target, address)] = references.as_slice() {
            if matches!(fixup.kind, FixupKind::Relative(_))
                && *target == Some(fixup.section)
                && id.is_none_or(|id| !self.object.symbols[id].global)
            {
                value = value
                    .checked_add(i128::from(*address) - i128::from(fixup.offset) - 4)
                    .ok_or("expression overflow")?;
            } else {
                let id = id.ok_or("cannot relocate this use of the location counter")?;
                let (kind, adjustment) = match fixup.kind {
                    FixupKind::Relative(kind) => (kind, -4),
                    FixupKind::Absolute(8) => (1, 0),
                    FixupKind::Absolute(4) => (10, 0),
                    FixupKind::Signed32 => (11, 0),
                    _ => return Err("relocations require a 32- or 64-bit field".into()),
                };
                let addend = value
                    .checked_add(adjustment)
                    .and_then(|value| i64::try_from(value).ok())
                    .ok_or("relocation addend overflow")?;
                if matches!(section.contents, Contents::ZeroFill(_)) {
                    return Err("relocations require a file-backed section".into());
                }
                section.relocations.push(Relocation {
                    offset: fixup.offset,
                    symbol: id,
                    kind,
                    addend,
                });
                return Ok(());
            }
        } else if !references.is_empty() {
            return Err(
                "expression must be absolute or reference one symbol plus a constant".into(),
            );
        } else if matches!(fixup.kind, FixupKind::Relative(_)) {
            return Err("relative target must refer to a label".into());
        }

        let bits = u32::from(width) * 8;
        let min = -(1i128 << (bits - 1));
        let max = if matches!(fixup.kind, FixupKind::Relative(_) | FixupKind::Signed32) {
            (1i128 << (bits - 1)) - 1
        } else {
            (1i128 << bits) - 1
        };
        if !(min..=max).contains(&value) {
            return Err(format!("value does not fit in a {bits}-bit field"));
        }
        match &mut section.contents {
            Contents::Bytes(bytes) => {
                let offset = fixup.offset as usize;
                bytes[offset..offset + width as usize]
                    .copy_from_slice(&value.to_le_bytes()[..width as usize]);
            }
            Contents::ZeroFill(_) if value == 0 => {}
            Contents::ZeroFill(_) => return Err("NOBITS sections require zero fill".into()),
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Register {
    id: u8,
    wide: bool,
}

fn register(text: &str) -> Option<Register> {
    const WIDE: [&str; 16] = [
        "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12",
        "r13", "r14", "r15",
    ];
    const NARROW: [&str; 16] = [
        "eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi", "r8d", "r9d", "r10d", "r11d",
        "r12d", "r13d", "r14d", "r15d",
    ];
    for (wide, names) in [(true, WIDE), (false, NARROW)] {
        if let Some(id) = names
            .iter()
            .position(|name| name.eq_ignore_ascii_case(text))
        {
            return Some(Register { id: id as u8, wide });
        }
    }
    None
}

fn identifier(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'.' | b'$'))
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$'))
}

fn number(text: &str) -> Option<i128> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return i128::from_str_radix(hex, 16).ok();
    }
    if let Some(binary) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        return i128::from_str_radix(binary, 2).ok();
    }
    if text.len() > 1 && text.starts_with('0') {
        return i128::from_str_radix(text, 8).ok();
    }
    text.parse().ok()
}

fn unsigned(text: &str) -> Result<u64> {
    number(text)
        .and_then(|number| u64::try_from(number).ok())
        .ok_or_else(|| format!("expected a nonnegative integer, got {text}"))
}

fn byte_argument(text: Option<&str>) -> Result<u8> {
    match text {
        None => Ok(0),
        Some(text) => u8::try_from(unsigned(text)?).map_err(|_| "fill byte is out of range".into()),
    }
}

fn constant(expression: &Expression) -> Result<Option<i128>> {
    let mut value = 0;
    for (sign, term) in &expression.terms {
        let Term::Number(number) = term else {
            return Ok(None);
        };
        add(&mut value, *sign, *number)?;
    }
    Ok(Some(value))
}

fn add(value: &mut i128, sign: i128, term: i128) -> Result {
    *value = sign
        .checked_mul(term)
        .and_then(|term| value.checked_add(term))
        .ok_or("expression overflow")?;
    Ok(())
}

fn without_comment(line: &str) -> &str {
    let mut quoted = false;
    for (index, byte) in line.bytes().enumerate() {
        match byte {
            b'"' => quoted = !quoted,
            b'#' if !quoted => return &line[..index],
            _ => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use oscraft_object::elf::Elf;

    #[test]
    fn resolves_forward_labels_and_relocates_external_references() {
        let bytes = assemble("call .Lnext\n.quad ext + 2\n.Lnext: ret\n").unwrap();
        let elf = Elf::parse(&bytes).unwrap();
        let text = elf.section(1).unwrap();
        assert_eq!(
            elf.section_data(&text).unwrap(),
            &[0xe8, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xc3]
        );
        let index = (0..elf.header.section_count)
            .find(|index| elf.section(*index).unwrap().name == b".rela.text")
            .unwrap();
        let record = elf.relocations(index).unwrap().next().unwrap().unwrap();
        assert_eq!((record.offset, record.kind, record.addend), (5, 1, Some(2)));
    }

    #[test]
    fn reports_syntax_and_fixup_locations() {
        for (source, expected) in [
            ("nop\n  bad: bogus\n", "2:8:"),
            ("nop\n  .byte 256\n", "2:3:"),
            (".bss\n.skip 1, 1\n", "2:1:"),
        ] {
            let diagnostic = assemble(source).unwrap_err().to_string();
            assert!(diagnostic.starts_with(expected), "{diagnostic}");
        }
    }
}
