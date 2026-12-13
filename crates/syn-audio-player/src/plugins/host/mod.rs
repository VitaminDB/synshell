use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rhai::{Array, Dynamic, Engine, EvalAltResult, Map, Position};

fn err(msg: impl Into<String>) -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorRuntime(Dynamic::from(msg.into()), Position::NONE))
}

type R<T> = Result<T, Box<EvalAltResult>>;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn client() -> &'static reqwest::blocking::Client {
    static C: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .user_agent("Mozilla/5.0 (Linux; Android 13) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Mobile Safari/537.36")
            .timeout(Duration::from_secs(25))
            .build()
            .unwrap_or_default()
    })
}

fn pairs(m: &Map) -> Vec<(String, String)> {
    m.iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                if v.is_string() {
                    v.clone().into_string().unwrap_or_default()
                } else {
                    v.to_string()
                },
            )
        })
        .collect()
}

fn http_get(url: &str, query: &Map, headers: &Map) -> R<String> {
    let mut rq = client().get(url).query(&pairs(query));
    for (k, v) in pairs(headers) {
        rq = rq.header(k, v);
    }
    let resp = rq.send().map_err(|e| err(format!("сеть: {e}")))?;
    let code = resp.status();
    if !code.is_success() {
        return Err(err(format!("HTTP {}", code.as_u16())));
    }
    resp.text().map_err(|e| err(format!("сеть: {e}")))
}

fn cache() -> &'static Mutex<HashMap<String, (serde_json::Value, u64)>> {
    static C: OnceLock<Mutex<HashMap<String, (serde_json::Value, u64)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a') as u32 + 26,
            b'0'..=b'9' => (c - b'0') as u32 + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        })
    };
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(j) = tail.find(';').filter(|j| *j <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        match &tail[1..j] {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            "nbsp" => out.push(' '),
            "laquo" => out.push('«'),
            "raquo" => out.push('»'),
            "ndash" => out.push('–'),
            "mdash" => out.push('—'),
            ent => {
                let code = match ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => ent.strip_prefix('#').and_then(|d| d.parse::<u32>().ok()),
                };
                match code.and_then(char::from_u32) {
                    Some(c) => out.push(c),
                    None => out.push_str(&tail[..=j]),
                }
            }
        }
        rest = &tail[j + 1..];
    }
    out.push_str(rest);
    out
}

pub fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

pub fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}=\"");
    let rest = &tag[tag.find(&pat)? + pat.len()..];
    Some(&rest[..rest.find('"')?])
}

pub fn inner(s: &str, mark: &str) -> String {
    let Some(i) = s.find(mark) else {
        return String::new();
    };
    let rest = &s[i..];
    let Some(open) = rest.find('>') else {
        return String::new();
    };
    let body = &rest[open + 1..];
    let end = body.find("</").unwrap_or(body.len());
    decode(strip_tags(&body[..end]).trim())
}

pub fn register(e: &mut Engine) {
    e.register_fn("http_get", |url: &str| http_get(url, &Map::new(), &Map::new()));
    e.register_fn("http_get", |url: &str, q: Map| http_get(url, &q, &Map::new()));
    e.register_fn("http_get", |url: &str, q: Map, h: Map| http_get(url, &q, &h));
    e.register_fn("parse_json", |s: &str| -> R<Dynamic> {
        let v: serde_json::Value = serde_json::from_str(s).map_err(|e| err(format!("json: {e}")))?;
        rhai::serde::to_dynamic(&v)
    });
    e.register_fn("to_json", |d: Dynamic| -> R<String> {
        let v: serde_json::Value = rhai::serde::from_dynamic(&d)?;
        Ok(v.to_string())
    });
    e.register_fn("md5_hex", |s: &str| md5_hex(s.as_bytes()));
    e.register_fn("url_encode", |s: &str| url_encode(s));
    e.register_fn("base64_decode", |s: &str| -> String {
        base64_decode(s)
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default()
    });
    e.register_fn("now_ms", || now_ms() as i64);
    e.register_fn("join", |a: Array, sep: &str| -> String {
        a.iter()
            .map(|x| {
                if x.is_string() {
                    x.clone().into_string().unwrap_or_default()
                } else {
                    x.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(sep)
    });
    e.register_fn("html_blocks", |s: &str, mark: &str| -> Array {
        let mut out = Array::new();
        if mark.is_empty() {
            return out;
        }
        let mut rest = s;
        while let Some(i) = rest.find(mark) {
            let chunk = &rest[i + mark.len()..];
            out.push(Dynamic::from(chunk[..chunk.find(mark).unwrap_or(chunk.len())].to_string()));
            rest = chunk;
        }
        out
    });
    e.register_fn("html_tag", |s: &str, mark: &str| -> String {
        let Some(i) = s.find(mark) else {
            return String::new();
        };
        let rest = &s[i..];
        rest[..rest.find('>').map(|j| j + 1).unwrap_or(rest.len())].to_string()
    });
    e.register_fn("html_attr", |tag: &str, name: &str| -> String {
        attr(tag, name).map(decode).unwrap_or_default()
    });
    e.register_fn("html_inner", |s: &str, mark: &str| inner(s, mark));
    e.register_fn("html_text", |s: &str| decode(strip_tags(s).trim()));
    e.register_fn("between", |s: &str, a: &str, b: &str| -> String {
        let Some(i) = s.find(a) else {
            return String::new();
        };
        let rest = &s[i + a.len()..];
        rest.find(b).map(|j| rest[..j].to_string()).unwrap_or_default()
    });
    e.register_fn("after", |s: &str, a: &str| -> String {
        s.find(a).map(|i| s[i + a.len()..].to_string()).unwrap_or_default()
    });
    e.register_fn("before", |s: &str, b: &str| -> String {
        s.find(b).map(|i| s[..i].to_string()).unwrap_or_default()
    });
    e.register_fn("cache_get", |k: &str| -> Dynamic {
        let now = now_ms();
        cache()
            .lock()
            .ok()
            .and_then(|m| {
                m.get(k)
                    .filter(|(_, until)| *until > now)
                    .and_then(|(v, _)| rhai::serde::to_dynamic(v).ok())
            })
            .unwrap_or(Dynamic::UNIT)
    });
    e.register_fn("cache_set", |k: &str, v: Dynamic, secs: i64| {
        if let Ok(mut m) = cache().lock() {
            let v: serde_json::Value = rhai::serde::from_dynamic(&v).unwrap_or_default();
            m.insert(k.to_string(), (v, now_ms() + secs.max(0) as u64 * 1000));
        }
    });
    e.register_fn("cache_clear", |k: &str| {
        if let Ok(mut m) = cache().lock() {
            m.remove(k);
        }
    });
}
