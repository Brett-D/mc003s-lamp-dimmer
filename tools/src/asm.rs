use std::collections::BTreeMap;

type Names<'a> = BTreeMap<&'a str, u16>;

fn number(s: &str) -> Result<u16, String> {
    if let Some(hex) = s.strip_prefix("0x") {
        u16::from_str_radix(hex, 16)
    } else {
        s.parse()
    }
    .map_err(|_| format!("invalid number: {s}"))
}

fn define<'a>(names: &mut Names<'a>, name: &'a str, n: u16) -> Result<(), String> {
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!("invalid symbol: {name}"));
    }
    if names.insert(name, n).is_some() {
        return Err(format!("duplicate symbol: {name}"));
    }
    Ok(())
}

fn encode(tokens: &[&str], names: &Names, target_limit: u16) -> Result<u16, String> {
    let value = |s: &str, max: u16| {
        let n = match names.get(s) {
            Some(&n) => n,
            None => number(s)?,
        };
        if n > max {
            Err(format!("{s} out of range 0..{max}"))
        } else {
            Ok(n)
        }
    };
    Ok(match tokens {
        ["nop"] => 0,
        ["clrwdt"] => 2,
        ["return"] => 0x7c,
        [op @ ("call" | "goto"), t] => {
            (if *op == "call" { 0x1000 } else { 0x1800 }) | value(t, target_limit)?
        }
        [op @ ("movia" | "xoria" | "andia" | "addia"), k] => {
            let base = match *op {
                "movia" => 0x3200,
                "xoria" => 0x3400,
                "addia" => 0x3800,
                _ => 0x3a00,
            };
            base | value(k, 255)?
        }
        [op @ ("movar" | "clrr"), r] => {
            (if *op == "movar" { 0x80 } else { 0x180 }) | value(r, 127)?
        }
        [op @ ("movr" | "incr" | "decr" | "decrsz" | "subar" | "xorar" | "iorar" | "swapr" | "addar"), r, d] => {
            let base = match *op {
                "movr" => 0x300,
                "incr" => 0x800,
                "decr" => 0x600,
                "decrsz" => 0x700,
                "xorar" => 0xb00,
                "iorar" => 0xf00,
                "swapr" => 0xd00,
                "addar" => 0x500,
                _ => 0xa00,
            };
            base | (value(d, 1)? << 7) | value(r, 127)?
        }
        [op @ ("btrss" | "btrsc" | "bsr" | "bcr"), r, b] => {
            let base = match *op {
                "btrss" => 0x2000,
                "btrsc" => 0x2400,
                "bsr" => 0x2800,
                _ => 0x2c00,
            };
            base | (value(b, 7)? << 7) | value(r, 127)?
        }
        _ => {
            return Err(format!(
                "unsupported instruction or operand count: {}",
                tokens.join(" ")
            ));
        }
    })
}

fn parse<'a>(source: &'a str, origin: u16, linked: bool, overrides: Option<&BTreeMap<&str, u16>>) -> Result<(Vec<u16>, Names<'a>), String> {
    if origin >= 2048 {
        return Err("assembly origin outside program ROM".into());
    }
    let mut names = Names::new();
    let mut lines = Vec::new();
    let mut conditions = Vec::new();
    let mut active = true;
    for (i, line) in source.lines().enumerate() {
        let mut tokens: Vec<_> = line
            .split(';')
            .next()
            .unwrap()
            .split_ascii_whitespace()
            .collect();
        if tokens.first() == Some(&".if") {
            if tokens.len() != 2 {
                return Err(format!("line {}: expected .if symbol", i + 1));
            }
            let value = names.get(tokens[1]).copied().ok_or_else(|| format!("line {}: unknown condition {}", i + 1, tokens[1]))?;
            conditions.push(active);
            active &= value != 0;
            continue;
        }
        if tokens.first() == Some(&".endif") {
            if tokens.len() != 1 {
                return Err(format!("line {}: expected .endif", i + 1));
            }
            active = conditions.pop().ok_or_else(|| format!("line {}: unmatched .endif", i + 1))?;
            continue;
        }
        if !active {
            continue;
        }
        if let Some(label) = tokens.first().and_then(|t| t.strip_suffix(':')) {
            define(&mut names, label, origin + lines.len() as u16)
                .map_err(|e| format!("line {}: {e}", i + 1))?;
            tokens.remove(0);
        }
        match tokens.as_slice() {
            [] => continue,
            [".equ", name, n] => number(n)
                .and_then(|v| define(&mut names, name, overrides.and_then(|m| m.get(name)).copied().unwrap_or(v)))
                .map_err(|e| format!("line {}: {e}", i + 1))?,
            _ => lines.push((i + 1, tokens)),
        }
        if origin as usize + lines.len() > 2048 {
            return Err("program exceeds 2048 words".into());
        }
    }
    if !conditions.is_empty() {
        return Err("unterminated .if".into());
    }
    if lines.is_empty() {
        return Err("empty source".into());
    }
    let words = lines
        .iter()
        .map(|(i, t)| {
            let limit = if linked { 2047 } else { lines.len() as u16 - 1 };
            encode(t, &names, limit).map_err(|e| format!("line {i}: {e}"))
        })
        .collect::<Result<_, _>>()?;
    Ok((words, names))
}

pub fn assemble(source: &str) -> Result<Vec<u16>, String> {
    parse(source, 0, false, None).map(|(words, _)| words)
}

pub fn assemble_at(source: &str, origin: u16) -> Result<Vec<u16>, String> {
    parse(source, origin, true, None).map(|(words, _)| words)
}

pub fn symbols(source: &str, origin: u16) -> Result<(Vec<u16>, BTreeMap<String, u16>), String> {
    let (words, names) = parse(source, origin, true, None)?;
    Ok((words, names.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
}

pub fn configured(source: &str, origin: u16, overrides: &BTreeMap<&str, u16>) -> Result<(Vec<u16>, BTreeMap<String, u16>), String> {
    let (words, names) = parse(source, origin, true, Some(overrides))?;
    Ok((words, names.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_encodings() {
        assert_eq!(assemble("bsr 3 5\nbcr 3 5").unwrap(), [0x2a83, 0x2e83]);
        let p=assemble("goto start\nnop\nstart: movia 0x25\nmovar 0x74\nmovr 4 0\nincr 4 1\nbtrss 3 2\nbtrsc 3 0\ncall start\nreturn").unwrap();
        assert_eq!(
            p,
            [
                0x1802, 0, 0x3225, 0x00f4, 0x0304, 0x0884, 0x2103, 0x2403, 0x1002, 0x007c
            ]
        );
    }

    #[test]
    fn conditional_words_preserve_default_and_override() {
        let source = ".equ enabled 1\n.if enabled\nmovia 1\n.endif\nmovia 2";
        assert_eq!(assemble(source).unwrap(), [0x3201, 0x3202]);
        assert_eq!(configured(source, 0, &BTreeMap::from([("enabled", 0)])).unwrap().0, [0x3202]);
    }
    #[test]
    fn rejects_bad_code() {
        for text in [
            "goto absent",
            "goto 1",
            "a: nop\na: return",
            "movia 256",
            "btrss 3 8",
            "incr 128 1",
            "movr 0 2",
            "clrr 1 0",
            "xoria -1",
        ] {
            assert!(assemble(text).is_err(), "{text}");
        }
        assert!(assemble(&"nop\n".repeat(2049)).is_err());
    }

    #[test]
    fn linked_labels_and_stock_targets_are_absolute() {
        let (words, labels) = symbols("entry: goto stock\ncall entry\nstock: nop", 0x680).unwrap();
        assert_eq!(words, [0x1e82, 0x1680, 0]);
        assert_eq!(labels["entry"], 0x680);
        assert_eq!(labels["stock"], 0x682);
        assert_eq!(assemble_at("call 0x194\nreturn", 0x680).unwrap(), [0x1194, 0x7c]);
    }
}
