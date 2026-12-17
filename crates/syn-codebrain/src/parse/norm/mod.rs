use std::collections::BTreeSet;

const KEYWORDS: &[&str] = &[
    "fn", "pub", "let", "mut", "if", "else", "match", "for", "while", "loop", "in", "return",
    "break", "continue", "struct", "enum", "trait", "impl", "where", "type", "const", "static",
    "async", "await", "move", "ref", "as", "unsafe", "use", "mod", "crate", "self", "Self",
    "super", "true", "false", "Some", "None", "Ok", "Err", "Vec", "Option", "Result", "String",
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    "f32", "f64", "bool", "str", "char", "dyn", "Box",
];

const PUNCT: &[u8] = b"{}()[];,:.?!=<>+-*/%&|^@";

pub fn normalize_code_tokens(code: &str) -> (String, String) {
    let b = code.as_bytes();
    let n = b.len();
    let mut tokens: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < n {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < n && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i = skip_block_comment(b, i);
        } else if c == b'#' && attr_open(b, i).is_some() {
            i = skip_balanced(b, attr_open(b, i).unwrap_or(i));
        } else if let Some(end) = raw_string_end(b, i) {
            tokens.push("STR");
            i = end;
        } else if c == b'"' || (c == b'b' && b.get(i + 1) == Some(&b'"')) {
            tokens.push("STR");
            i = skip_quoted(b, if c == b'b' { i + 1 } else { i }, b'"');
        } else if c == b'\'' || (c == b'b' && b.get(i + 1) == Some(&b'\'')) {
            let q = if c == b'b' { i + 1 } else { i };
            match char_literal_end(b, q) {
                Some(end) => {
                    tokens.push("CHR");
                    i = end;
                }
                None => {
                    i = q + 1;
                    while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                        i += 1;
                    }
                }
            }
        } else if c.is_ascii_digit() {
            tokens.push("NUM");
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                if b[i] == b'.' && b.get(i + 1) == Some(&b'.') {
                    break;
                }
                i += 1;
            }
        } else if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 {
            let start = i;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 0x80) {
                i += 1;
            }
            let ident = &code[start..i];
            tokens.push(KEYWORDS.iter().find(|k| **k == ident).copied().unwrap_or("ID"));
        } else {
            if PUNCT.contains(&c) {
                tokens.push(&code[i..i + 1]);
            }
            i += 1;
        }
    }
    let joined = tokens.join(" ");
    let hash = blake3::hash(joined.as_bytes()).to_hex().to_string();
    (hash, joined)
}

fn skip_block_comment(b: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < b.len() {
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            depth += 1;
            i += 2;
        } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    b.len()
}

fn attr_open(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    if b.get(j) == Some(&b'!') {
        j += 1;
    }
    (b.get(j) == Some(&b'[')).then_some(j)
}

fn skip_balanced(b: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    let mut i = open;
    while i < b.len() {
        match b[i] {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            b'"' => {
                i = skip_quoted(b, i, b'"');
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    b.len()
}

fn skip_quoted(b: &[u8], open: usize, q: u8) -> usize {
    let mut i = open + 1;
    while i < b.len() {
        if b[i] == b'\\' {
            i += 2;
        } else if b[i] == q {
            return i + 1;
        } else {
            i += 1;
        }
    }
    b.len()
}

fn raw_string_end(b: &[u8], i: usize) -> Option<usize> {
    if i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_') {
        return None;
    }
    let mut j = i;
    if matches!(b.get(j), Some(b'b' | b'c')) {
        j += 1;
    }
    if b.get(j) != Some(&b'r') {
        return None;
    }
    j += 1;
    let mut hashes = 0;
    while b.get(j) == Some(&b'#') {
        hashes += 1;
        j += 1;
    }
    if b.get(j) != Some(&b'"') {
        return None;
    }
    j += 1;
    while j < b.len() {
        if b[j] == b'"' && b[j + 1..].iter().take(hashes).filter(|&&h| h == b'#').count() == hashes {
            return Some(j + 1 + hashes);
        }
        j += 1;
    }
    Some(b.len())
}

fn char_literal_end(b: &[u8], q: usize) -> Option<usize> {
    let next = *b.get(q + 1)?;
    if next == b'\\' {
        let mut k = q + 2;
        while k < b.len() && k < q + 14 {
            if b[k] == b'\'' {
                return Some(k + 1);
            }
            k += 1;
        }
        return None;
    }
    let width = utf8_width(next);
    (b.get(q + 1 + width) == Some(&b'\'')).then_some(q + 2 + width)
}

fn utf8_width(lead: u8) -> usize {
    match lead {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

pub fn jaccard_shingles(a: &str, b: &str, k: usize) -> f32 {
    jaccard_sets(&token_shingles(a, k), &token_shingles(b, k))
}

pub fn jaccard_sets(sa: &BTreeSet<u64>, sb: &BTreeSet<u64>) -> f32 {
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let inter = sa.intersection(sb).count();
    let union = sa.len() + sb.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f32 / union as f32
    }
}

pub fn token_shingles(norm: &str, k: usize) -> BTreeSet<u64> {
    let toks: Vec<&str> = norm.split_whitespace().collect();
    let mut set = BTreeSet::new();
    if toks.len() < k {
        if !toks.is_empty() {
            set.insert(hash64(norm.as_bytes()));
        }
        return set;
    }
    for win in toks.windows(k) {
        let mut hasher = blake3::Hasher::new();
        for t in win {
            hasher.update(t.as_bytes());
            hasher.update(b" ");
        }
        let h = hasher.finalize();
        set.insert(u64::from_le_bytes(h.as_bytes()[..8].try_into().unwrap_or([0; 8])));
    }
    set
}

fn hash64(bytes: &[u8]) -> u64 {
    let h = blake3::hash(bytes);
    u64::from_le_bytes(h.as_bytes()[..8].try_into().unwrap_or([0; 8]))
}

#[cfg(test)]
mod tests;
