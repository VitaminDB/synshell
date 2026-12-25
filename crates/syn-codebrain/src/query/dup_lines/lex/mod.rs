#[derive(Debug, Clone, Copy)]
pub struct Token {
    pub hash: u64,
    pub line: u32,
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

fn hash_slice(tag: u8, bytes: &[u8]) -> u64 {
    let mut h = FNV_OFFSET ^ u64::from(tag);
    h = h.wrapping_mul(FNV_PRIME);
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

pub fn tokenize(src: &str, is_rust: bool) -> Vec<Token> {
    let b = src.as_bytes();
    let n = b.len();
    let mut out = Vec::with_capacity(n / 5);
    let mut i = 0usize;
    let mut line = 1u32;

    while i < n {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if i + 1 < n && c == b'/' && b[i + 1] == b'/' {
            i += 2;
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < n && c == b'/' && b[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if b[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if is_rust && i + 1 < n && b[i] == b'/' && b[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < n && b[i] == b'*' && b[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if is_rust && matches!(c, b'r' | b'b' | b'c') {
            if let Some((next, add_lines, content_start, content_end)) = scan_rust_prefixed_str(b, i) {
                if add_lines == 0 {
                    out.push(Token { hash: hash_slice(b'S', &b[i..next]), line });
                } else {
                    tokenize_string_body(&b[content_start..content_end], line, &mut out);
                }
                line += add_lines;
                i = next;
                continue;
            }
        }
        if c == b'"' {
            let start = i;
            let start_line = line;
            i += 1;
            while i < n {
                if b[i] == b'\\' && i + 1 < n {
                    if b[i + 1] == b'\n' {
                        line += 1;
                    }
                    i += 2;
                } else if b[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
            if line == start_line {
                out.push(Token { hash: hash_slice(b'S', &b[start..i]), line: start_line });
            } else {
                let end = if i > start + 1 && b[i - 1] == b'"' { i - 1 } else { i };
                tokenize_string_body(&b[start + 1..end], start_line, &mut out);
            }
            continue;
        }
        if c == b'\'' {
            if let Some(next) = scan_char_literal(b, i) {
                out.push(Token { hash: hash_slice(b'C', &b[i..next]), line });
                i = next;
                continue;
            }
            if is_rust && i + 1 < n && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'_') {
                let start = i;
                i += 2;
                while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                out.push(Token { hash: hash_slice(b'L', &b[start..i]), line });
                continue;
            }
            out.push(Token { hash: hash_slice(b'P', &b[i..i + 1]), line });
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            i += 1;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token { hash: hash_slice(b'I', &b[start..i]), line });
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token { hash: hash_slice(b'N', &b[start..i]), line });
            continue;
        }
        out.push(Token { hash: hash_slice(b'P', &b[i..i + 1]), line });
        i += 1;
    }
    out
}

fn tokenize_string_body(b: &[u8], start_line: u32, out: &mut Vec<Token>) {
    let n = b.len();
    let mut i = 0usize;
    let mut line = start_line;
    while i < n {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            i += 1;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token { hash: hash_slice(b'T', &b[start..i]), line });
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token { hash: hash_slice(b'D', &b[start..i]), line });
            continue;
        }
        out.push(Token { hash: hash_slice(b'Q', &b[i..i + 1]), line });
        i += 1;
    }
}

fn scan_rust_prefixed_str(b: &[u8], i: usize) -> Option<(usize, u32, usize, usize)> {
    let n = b.len();
    let c = b[i];
    if c == b'b' && i + 1 < n && b[i + 1] == b'\'' {
        return scan_char_literal(b, i + 1).map(|end| (end, 0, i, end));
    }
    if matches!(c, b'b' | b'c') && i + 1 < n && b[i + 1] == b'"' {
        let content_start = i + 2;
        let mut k = content_start;
        let mut nl = 0u32;
        while k < n {
            if b[k] == b'\\' && k + 1 < n {
                if b[k + 1] == b'\n' {
                    nl += 1;
                }
                k += 2;
            } else if b[k] == b'"' {
                return Some((k + 1, nl, content_start, k));
            } else {
                if b[k] == b'\n' {
                    nl += 1;
                }
                k += 1;
            }
        }
        return Some((n, nl, content_start, n));
    }
    let j = if c == b'r' {
        i + 1
    } else if i + 1 < n && b[i + 1] == b'r' {
        i + 2
    } else {
        return None;
    };
    let mut h = 0usize;
    while j + h < n && b[j + h] == b'#' {
        h += 1;
    }
    if j + h >= n || b[j + h] != b'"' {
        return None;
    }
    let content_start = j + h + 1;
    let mut k = content_start;
    let mut nl = 0u32;
    while k < n {
        if b[k] == b'\n' {
            nl += 1;
            k += 1;
            continue;
        }
        if b[k] == b'"' && k + h < n && b[k + 1..=k + h].iter().all(|&x| x == b'#') {
            return Some((k + 1 + h, nl, content_start, k));
        }
        k += 1;
    }
    Some((n, nl, content_start, n))
}

fn scan_char_literal(b: &[u8], i: usize) -> Option<usize> {
    let n = b.len();
    if i + 2 < n && b[i + 1] != b'\'' && b[i + 1] != b'\\' && b[i + 1] != b'\n' && b[i + 2] == b'\'' {
        return Some(i + 3);
    }
    if i + 3 < n && b[i + 1] == b'\\' {
        let mut k = i + 2;
        while k < n && b[k] != b'\'' && b[k] != b'\n' && k < i + 12 {
            k += 1;
        }
        if k < n && b[k] == b'\'' {
            return Some(k + 1);
        }
    }
    None
}
