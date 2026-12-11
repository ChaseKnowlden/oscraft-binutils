//! The non-template Itanium subset used by simple C++ symbols and legacy Rust names.

pub fn name(symbol: &str) -> String {
    decode(symbol).unwrap_or_else(|| symbol.into())
}

fn decode(symbol: &str) -> Option<String> {
    let mut rest = symbol.strip_prefix("_Z")?;
    let nested = rest.starts_with('N');
    if nested {
        rest = &rest[1..];
    }
    let mut parts = Vec::new();
    loop {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let length = rest[..digits].parse::<usize>().ok()?;
        if length == 0 {
            return None;
        }
        let (part, tail) = rest.get(digits..)?.split_at_checked(length)?;
        parts.push(part);
        rest = tail;
        if !nested {
            break;
        }
        if let Some(tail) = rest.strip_prefix('E') {
            rest = tail;
            break;
        }
    }
    if rest.is_empty() {
        return Some(parts.join("::"));
    }
    let mut arguments = Vec::new();
    if rest != "v" {
        for ty in rest.bytes() {
            arguments.push(match ty {
                b'b' => "bool",
                b'c' => "char",
                b'i' => "int",
                b'j' => "unsigned int",
                b'l' => "long",
                b'm' => "unsigned long",
                b'f' => "float",
                b'd' => "double",
                b'x' => "long long",
                b'y' => "unsigned long long",
                _ => return None,
            });
        }
    }
    Some(format!("{}({})", parts.join("::"), arguments.join(", ")))
}
