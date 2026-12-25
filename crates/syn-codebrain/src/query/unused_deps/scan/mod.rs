use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok<'a> {
    Ident(&'a str),
    ColonColon,
    Bang,
    Dot,
    Semi,
    Comma,
    LBrace,
    RBrace,
    PathEnd,
    Other,
}

pub fn collect_used_crates(src: &str, out: &mut HashSet<String>) {
    let toks = tokenize_rust(src);
    let n = toks.len();
    let mut i = 0;

    while i < n {
        if let Tok::Ident(w) = toks[i] {
            if w == "extern" && i + 2 < n {
                if let (Tok::Ident("crate"), Tok::Ident(name)) = (&toks[i + 1], &toks[i + 2]) {
                    record_crate(name, out);
                    i += 3;
                    continue;
                }
            }
            if w == "use" {
                let mut j = i + 1;
                if j < n && toks[j] == Tok::ColonColon {
                    j += 1;
                }
                if j < n {
                    match &toks[j] {
                        Tok::Ident(name) => {
                            if j + 1 < n
                                && matches!(
                                    toks[j + 1],
                                    Tok::ColonColon
                                        | Tok::Semi
                                        | Tok::Comma
                                        | Tok::RBrace
                                        | Tok::Ident("as")
                                )
                            {
                                record_crate(name, out);
                            }
                        }
                        Tok::LBrace => {
                            scan_use_group(&toks, j + 1, out);
                        }
                        _ => {}
                    }
                }
            }
            if i + 1 < n && toks[i + 1] == Tok::ColonColon && is_root_path_start(&toks, i) {
                record_crate(w, out);
            } else if i + 1 < n && toks[i + 1] == Tok::Bang && is_root_macro_start(&toks, i) {
                record_crate(w, out);
            }
        }
        i += 1;
    }
}

fn scan_use_group(toks: &[Tok<'_>], start: usize, out: &mut HashSet<String>) {
    let mut depth = 1usize;
    let mut expect_item = true;
    let mut i = start;
    while i < toks.len() && depth > 0 {
        match &toks[i] {
            Tok::LBrace => {
                depth += 1;
                expect_item = false;
            }
            Tok::RBrace => {
                depth -= 1;
                expect_item = false;
            }
            Tok::Comma if depth == 1 => {
                expect_item = true;
            }
            Tok::ColonColon if depth == 1 && expect_item => {}
            Tok::Ident(name) if depth == 1 && expect_item => {
                record_crate(name, out);
                expect_item = false;
            }
            _ if depth == 1 => {
                expect_item = false;
            }
            _ => {}
        }
        i += 1;
    }
}

fn is_root_path_start(toks: &[Tok<'_>], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    match toks[i - 1] {
        Tok::Dot => false,
        Tok::ColonColon => i == 1 || !matches!(toks[i - 2], Tok::Ident(_) | Tok::PathEnd),
        _ => true,
    }
}

fn is_root_macro_start(toks: &[Tok<'_>], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    !matches!(toks[i - 1], Tok::ColonColon | Tok::Dot)
}

fn record_crate(name: &str, out: &mut HashSet<String>) {
    if matches!(name, "self" | "Self" | "crate" | "super" | "std" | "core" | "alloc") {
        return;
    }
    if !out.contains(name) {
        out.insert(name.to_string());
    }
}

fn tokenize_rust(src: &str) -> Vec<Tok<'_>> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut out = Vec::with_capacity(n / 6);
    let mut i = 0;

    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if i + 1 < n && b == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < n && b == b'/' && bytes[i + 1] == b'*' {
            i = skip_block_comment(bytes, i + 2);
            continue;
        }
        if b == b'"' {
            i = skip_string(bytes, i + 1);
            out.push(Tok::Other);
            continue;
        }
        if matches!(b, b'r' | b'b' | b'c') {
            if let Some(next) = try_skip_prefixed_string(bytes, i) {
                i = next;
                out.push(Tok::Other);
                continue;
            }
        }
        if b == b'\'' {
            if let Some(next) = try_skip_char_literal(bytes, i) {
                i = next;
                out.push(Tok::Other);
                continue;
            }
            i += 1;
            while i < n && is_ident_continue(bytes[i]) {
                i += 1;
            }
            out.push(Tok::Other);
            continue;
        }
        if b == b'r' && i + 2 < n && bytes[i + 1] == b'#' && is_ident_start(bytes[i + 2]) {
            let start = i + 2;
            let mut end = start + 1;
            while end < n && is_ident_continue(bytes[end]) {
                end += 1;
            }
            out.push(Tok::Ident(&src[start..end]));
            i = end;
            continue;
        }
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < n && is_ident_continue(bytes[i]) {
                i += 1;
            }
            out.push(Tok::Ident(&src[start..i]));
            continue;
        }
        if i + 1 < n && b == b':' && bytes[i + 1] == b':' {
            out.push(Tok::ColonColon);
            i += 2;
            continue;
        }
        match b {
            b'!' => out.push(Tok::Bang),
            b'.' => out.push(Tok::Dot),
            b';' => out.push(Tok::Semi),
            b',' => out.push(Tok::Comma),
            b'{' => out.push(Tok::LBrace),
            b'}' => out.push(Tok::RBrace),
            b'>' | b')' | b']' => out.push(Tok::PathEnd),
            _ => out.push(Tok::Other),
        }
        i += 1;
    }
    out
}

fn skip_block_comment(bytes: &[u8], mut i: usize) -> usize {
    let n = bytes.len();
    let mut depth = 1usize;
    while i < n && depth > 0 {
        if i + 1 < n && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if i + 1 < n && bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    i
}

fn skip_string(bytes: &[u8], mut i: usize) -> usize {
    let n = bytes.len();
    while i < n {
        if bytes[i] == b'\\' {
            i += 2;
        } else if bytes[i] == b'"' {
            return i + 1;
        } else {
            i += 1;
        }
    }
    n
}

fn try_skip_prefixed_string(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    let b = bytes[i];
    if b == b'b' && i + 1 < n && bytes[i + 1] == b'\'' {
        return try_skip_char_literal(bytes, i + 1);
    }
    if matches!(b, b'b' | b'c') && i + 1 < n && bytes[i + 1] == b'"' {
        return Some(skip_string(bytes, i + 2));
    }
    let j = if b == b'r' {
        i + 1
    } else if i + 1 < n && bytes[i + 1] == b'r' {
        i + 2
    } else {
        return None;
    };
    let mut hashes = 0usize;
    while j + hashes < n && bytes[j + hashes] == b'#' {
        hashes += 1;
    }
    if j + hashes >= n || bytes[j + hashes] != b'"' {
        return None;
    }
    let mut k = j + hashes + 1;
    while k < n {
        if bytes[k] == b'"'
            && k + hashes < n
            && bytes[k + 1..=k + hashes].iter().all(|&c| c == b'#')
        {
            return Some(k + 1 + hashes);
        }
        k += 1;
    }
    Some(n)
}

fn try_skip_char_literal(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    if i + 2 < n && bytes[i + 1] != b'\'' && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
        return Some(i + 3);
    }
    if i + 3 < n && bytes[i + 1] == b'\\' {
        let mut k = i + 2;
        while k < n && bytes[k] != b'\'' && k < i + 12 {
            k += 1;
        }
        if k < n && bytes[k] == b'\'' {
            return Some(k + 1);
        }
    }
    None
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
