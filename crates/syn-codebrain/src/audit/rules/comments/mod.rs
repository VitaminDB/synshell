pub fn count_rust_comments(src: &str) -> Option<(usize, usize)> {
    let mut mode: u8 = 0;
    let mut block_depth: usize = 0;
    let mut raw_hashes: usize = 0;
    let mut first_line: Option<usize> = None;
    let mut count = 0usize;

    for (line_idx, line) in src.lines().enumerate() {
        let bytes = line.as_bytes();
        let n = bytes.len();
        let mut i = 0;
        let mut has_comment = block_depth > 0;
        while i < n {
            if block_depth > 0 {
                if i + 1 < n && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    block_depth += 1;
                    i += 2;
                } else if i + 1 < n && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    block_depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if mode == 1 {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'"' {
                    mode = 0;
                    i += 1;
                } else {
                    i += 1;
                }
                continue;
            }
            if mode == 2 {
                if bytes[i] == b'"' {
                    let ok = i + raw_hashes < n
                        && bytes[i + 1..=i + raw_hashes].iter().all(|&b| b == b'#');
                    if ok {
                        mode = 0;
                        i += 1 + raw_hashes;
                    } else {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
                continue;
            }
            let b = bytes[i];
            if i + 1 < n && b == b'/' && bytes[i + 1] == b'/' {
                has_comment = true;
                break;
            }
            if i + 1 < n && b == b'/' && bytes[i + 1] == b'*' {
                block_depth = 1;
                has_comment = true;
                i += 2;
                continue;
            }
            if b == b'"' {
                mode = 1;
                i += 1;
                continue;
            }
            if matches!(b, b'r' | b'b' | b'c') {
                let prev_ident = i > 0
                    && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
                if !prev_ident {
                    let mut j = 0;
                    if b == b'r' {
                        j = i + 1;
                    } else if i + 1 < n && bytes[i + 1] == b'r' {
                        j = i + 2;
                    } else if i + 1 < n && bytes[i + 1] == b'"' {
                        mode = 1;
                        i += 2;
                        continue;
                    }
                    if j > 0 {
                        let mut h = 0;
                        while j + h < n && bytes[j + h] == b'#' {
                            h += 1;
                        }
                        if j + h < n && bytes[j + h] == b'"' {
                            mode = 2;
                            raw_hashes = h;
                            i = j + h + 1;
                            continue;
                        }
                    }
                }
            }
            if b == b'\'' {
                if i + 2 < n && bytes[i + 1] != b'\'' && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
                    i += 3;
                    continue;
                }
                if i + 3 < n && bytes[i + 1] == b'\\' {
                    let mut k = i + 2;
                    while k < n && bytes[k] != b'\'' && k < i + 12 {
                        k += 1;
                    }
                    if k < n && bytes[k] == b'\'' {
                        i = k + 1;
                        continue;
                    }
                }
            }
            i += 1;
        }
        if has_comment {
            if first_line.is_none() {
                first_line = Some(line_idx + 1);
            }
            count += 1;
        }
    }
    first_line.map(|l| (l, count))
}
