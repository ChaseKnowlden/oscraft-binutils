//! Intel-syntax decoding for the assembler's x86-64 subset.

const REG32: [&str; 16] = [
    "eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi", "r8d", "r9d", "r10d", "r11d", "r12d",
    "r13d", "r14d", "r15d",
];
const REG64: [&str; 16] = [
    "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13",
    "r14", "r15",
];
const CONDITIONS: [&str; 16] = [
    "jo", "jno", "jb", "jae", "je", "jne", "jbe", "ja", "js", "jns", "jp", "jnp", "jl", "jge",
    "jle", "jg",
];

pub fn condition(mnemonic: &str) -> Option<u8> {
    let mnemonic = match mnemonic {
        "jc" | "jnae" => "jb",
        "jnb" | "jnc" => "jae",
        "jz" => "je",
        "jnz" => "jne",
        "jna" => "jbe",
        "jnbe" => "ja",
        "jpe" => "jp",
        "jpo" => "jnp",
        "jnge" => "jl",
        "jnl" => "jge",
        "jng" => "jle",
        "jnle" => "jg",
        other => other,
    };
    CONDITIONS
        .iter()
        .position(|condition| *condition == mnemonic)
        .map(|index| index as u8)
}

pub fn instruction(bytes: &[u8], address: u64) -> (usize, String) {
    let mut decoder = Decoder {
        bytes: &bytes[..bytes.len().min(15)],
        position: 0,
        rex: 0,
    };
    if let Some(text) = decoder.decode(address) {
        (decoder.position, text)
    } else {
        (1, format!(".byte 0x{:02x}", bytes[0]))
    }
}

struct Decoder<'a> {
    bytes: &'a [u8],
    position: usize,
    rex: u8,
}

impl Decoder<'_> {
    fn number(&mut self, length: usize) -> Option<u64> {
        let end = self.position + length;
        let mut data = [0; 8];
        data[..length].copy_from_slice(self.bytes.get(self.position..end)?);
        self.position = end;
        Some(u64::from_le_bytes(data))
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.number(1)? as u8)
    }

    fn displacement(&mut self, size: usize) -> Option<i64> {
        let value = self.number(size)?;
        Some(if size == 1 {
            value as i8 as i64
        } else {
            value as i32 as i64
        })
    }

    fn register(&self, id: u8) -> &'static str {
        let regs = if self.rex & 8 != 0 { REG64 } else { REG32 };
        regs[id as usize]
    }

    fn operands(&mut self) -> Option<(u8, &'static str, String)> {
        let modrm = self.byte()?;
        let mode = modrm >> 6;
        let group = (modrm >> 3) & 7;
        let reg = self.register(group | (self.rex & 4) << 1);
        let rm = modrm & 7;
        let extended_rm = rm | (self.rex & 1) << 3;
        if mode == 3 {
            return Some((group, reg, self.register(extended_rm).into()));
        }
        let mut expression = String::new();
        let mut displacement = match mode {
            1 => 1,
            2 => 4,
            _ => 0,
        };
        if rm == 4 {
            let sib = self.byte()?;
            let base = sib & 7;
            let index = (sib >> 3) & 7 | (self.rex & 2) << 2;
            if mode == 0 && base == 5 {
                displacement = 4;
            } else {
                expression.push_str(REG64[(base | (self.rex & 1) << 3) as usize]);
            }
            if index != 4 {
                if !expression.is_empty() {
                    expression.push('+');
                }
                expression.push_str(REG64[index as usize]);
                let scale = 1 << (sib >> 6);
                if scale != 1 {
                    expression.push_str(&format!("*{scale}"));
                }
            }
        } else if mode == 0 && rm == 5 {
            expression.push_str("rip");
            displacement = 4;
        } else {
            expression.push_str(REG64[extended_rm as usize]);
        }
        let value = if displacement != 0 {
            self.displacement(displacement)?
        } else {
            0
        };
        if expression.is_empty() {
            expression = format!("0x{:x}", value as u64);
        } else if value < 0 {
            expression.push_str(&format!("-0x{:x}", value.unsigned_abs()));
        } else if value > 0 {
            expression.push_str(&format!("+0x{value:x}"));
        }
        Some((group, reg, format!("[{expression}]")))
    }

    fn decode(&mut self, address: u64) -> Option<String> {
        if self.bytes.starts_with(&[0xf3, 0x0f, 0x1e, 0xfa]) {
            self.position = 4;
            return Some("endbr64".into());
        }
        let mut opcode = self.byte()?;
        let operand_override = opcode == 0x66;
        if operand_override {
            opcode = self.byte()?;
        }
        if (0x40..=0x4f).contains(&opcode) {
            self.rex = opcode & 15;
            opcode = self.byte()?;
        }
        let wide = self.rex & 8 != 0;
        let extended = (self.rex & 1) << 3;
        let op2 = if opcode == 0x0f {
            Some(self.byte()?)
        } else {
            None
        };
        if operand_override && !matches!((opcode, op2), (0x90, _) | (0x0f, Some(0x1f))) {
            return None;
        }
        let plain = match (opcode, op2) {
            (0x90, _) => "nop",
            (0xc3, _) => "ret",
            (0xc9, _) => "leave",
            (0xf4, _) => "hlt",
            (0xfa, _) => "cli",
            (0xfb, _) => "sti",
            (0xfc, _) => "cld",
            (0xac, _) => "lods",
            (0xee | 0xef, _) => "out",
            (0xcc, _) => "int3",
            (0xcf, _) if wide => "iretq",
            (0x0f, Some(5)) => "syscall",
            (0x0f, Some(7)) if wide => "sysretq",
            (0x0f, Some(0x0b)) => "ud2",
            (0x0f, Some(1)) if self.byte()? == 0xf8 => "swapgs",
            _ => "",
        };
        if !plain.is_empty() {
            return Some(match opcode {
                0xee => "out dx,al".into(),
                0xef => "out dx,eax".into(),
                0xac => "lods al,[rsi]".into(),
                _ => plain.into(),
            });
        }
        let branch = match (opcode, op2) {
            (0xe8, _) => Some(("call", 4)),
            (0xe9, _) => Some(("jmp", 4)),
            (0xeb, _) => Some(("jmp", 1)),
            (0x70..=0x7f, _) => Some((CONDITIONS[(opcode & 15) as usize], 1)),
            (0x0f, Some(op @ 0x80..=0x8f)) => Some((CONDITIONS[(op & 15) as usize], 4)),
            _ => None,
        };
        if let Some((mnemonic, size)) = branch {
            let displacement = self.displacement(size)?;
            return Some(format!(
                "{mnemonic} 0x{:x}",
                address
                    .wrapping_add(self.position as u64)
                    .wrapping_add_signed(displacement)
            ));
        }
        match opcode {
            0x50..=0x5f => {
                let mnemonic = if opcode < 0x58 { "push" } else { "pop" };
                return Some(format!(
                    "{mnemonic} {}",
                    REG64[((opcode & 7) | extended) as usize]
                ));
            }
            0xb8..=0xbf => {
                let name = if wide { "movabs" } else { "mov" };
                let register = self.register((opcode & 7) | extended);
                return Some(format!(
                    "{name} {register},0x{:x}",
                    self.number(if wide { 8 } else { 4 })?
                ));
            }
            _ => {}
        }
        let mnemonic = match (opcode, op2) {
            (0x01 | 0x03, _) => "add",
            (0x09 | 0x0b, _) => "or",
            (0x21 | 0x23, _) => "and",
            (0x29 | 0x2b, _) => "sub",
            (0x31 | 0x33, _) => "xor",
            (0x39 | 0x3b, _) => "cmp",
            (0x85, _) => "test",
            (0x89 | 0x8b, _) => "mov",
            (0x8d, _) => "lea",
            (0x0f, Some(0x1f)) => "nop",
            (0xc7 | 0x81 | 0x83 | 0xf7 | 0xff, _) => "",
            (op @ (0x05 | 0x0d | 0x25 | 0x2d | 0x35 | 0x3d | 0xa9), _) => {
                let name = if op == 0xa9 { "test" } else { alu(op >> 3) };
                let value = self.immediate(wide, 4)?;
                return Some(format!("{name} {},0x{value:x}", self.register(0)));
            }
            _ => return None,
        };
        if opcode == 0xff {
            self.rex |= 8;
        }
        let (group, register, mut rm) = self.operands()?;
        if rm.starts_with('[') && mnemonic != "lea" {
            rm = format!(
                "{} PTR {rm}",
                if self.rex & 8 != 0 { "QWORD" } else { "DWORD" }
            );
        }
        match (opcode, group) {
            (0xff, 2 | 4) => Some(format!("{} {rm}", if group == 2 { "call" } else { "jmp" })),
            (0xc7 | 0xf7, 0) | (0x81 | 0x83, _) => {
                let name = match opcode {
                    0xc7 => "mov",
                    0xf7 => "test",
                    _ => alu(group),
                };
                let value = self.immediate(wide, if opcode == 0x83 { 1 } else { 4 })?;
                Some(format!("{name} {rm},0x{value:x}"))
            }
            (0x0f, 0) if mnemonic == "nop" => Some(format!("nop {rm}")),
            (0x03 | 0x0b | 0x23 | 0x2b | 0x33 | 0x3b | 0x8b | 0x8d, _) => {
                Some(format!("{mnemonic} {register},{rm}"))
            }
            _ if !mnemonic.is_empty() && opcode != 0x0f => {
                Some(format!("{mnemonic} {rm},{register}"))
            }
            _ => None,
        }
    }

    fn immediate(&mut self, wide: bool, size: usize) -> Option<u64> {
        if wide || size == 1 {
            let signed = self.displacement(size)?;
            Some(if wide {
                signed as u64
            } else {
                signed as u32 as u64
            })
        } else {
            self.number(size)
        }
    }
}

fn alu(group: u8) -> &'static str {
    ["add", "or", "adc", "sbb", "and", "sub", "xor", "cmp"][(group & 7) as usize]
}
