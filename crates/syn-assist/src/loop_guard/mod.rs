use std::collections::{HashMap, HashSet};

const MAX_BUF: usize = 2048;
const CHECK_STRIDE: usize = 64;

#[derive(Default)]
pub struct LoopGuard {
    thinking: Channel,
    text: Channel,
    tool_text: Channel,
}

#[derive(Default)]
struct Channel {
    buf: String,
    since_check: usize,
}

impl Channel {
    fn push(&mut self, chunk: &str) -> bool {
        if chunk.is_empty() {
            return false;
        }
        self.buf.push_str(chunk);
        self.since_check += chunk.len();
        if self.buf.len() > MAX_BUF {
            let mut cut = self.buf.len() - MAX_BUF;
            while cut < self.buf.len() && !self.buf.is_char_boundary(cut) {
                cut += 1;
            }
            self.buf.drain(..cut);
        }
        if self.since_check < CHECK_STRIDE {
            return false;
        }
        self.since_check = 0;
        has_repetition_loop(&self.buf)
    }
}

impl LoopGuard {
    pub fn push_thinking(&mut self, chunk: &str) -> bool {
        self.thinking.push(chunk)
    }

    pub fn push_text(&mut self, chunk: &str) -> bool {
        self.text.push(chunk)
    }

    pub fn push_tool_text(&mut self, chunk: &str) -> bool {
        self.tool_text.push(chunk)
    }
}

fn is_trivial(s: &str) -> bool {
    s.chars().all(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '|' | '-' | '=' | '_' | '*' | '#' | '.' | ',' | ':' | ';' | '`' | '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}'
            )
    })
}

pub fn has_repetition_loop(buf: &str) -> bool {
    let b = buf.as_bytes();
    let n = b.len();
    if n < 120 {
        return false;
    }
    let max_p = 200.min(n / 6);
    for p in 6..=max_p {
        let unit = &b[n - p..];
        if (unit[0] & 0xC0) == 0x80 {
            continue;
        }
        let mut k = 1usize;
        let mut pos = n - p;
        while pos >= p && &b[pos - p..pos] == unit {
            k += 1;
            pos -= p;
        }
        if k >= 6 && p * k >= 120 {
            if let Ok(u) = std::str::from_utf8(unit) {
                if !is_trivial(u) {
                    return true;
                }
            }
        }
    }
    let start = n.saturating_sub(600);
    let tail = &b[start..];
    if tail.len() >= 300 {
        let w = 16usize;
        let mut counts: HashMap<&[u8], usize> = HashMap::with_capacity(tail.len());
        for i in 0..=tail.len() - w {
            let sub = &tail[i..i + w];
            let c = counts.entry(sub).or_insert(0);
            *c += 1;
            if *c >= 10 {
                let non_ws = sub.iter().filter(|&&x| !x.is_ascii_whitespace()).count();
                if non_ws >= 10 {
                    let s = String::from_utf8_lossy(sub);
                    if !is_trivial(&s) && gaps_repeat(tail, sub) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn gaps_repeat(tail: &[u8], mark: &[u8]) -> bool {
    let at: Vec<usize> = (0..=tail.len() - mark.len()).filter(|&i| tail[i..].starts_with(mark)).collect();
    let gaps: Vec<Vec<u8>> = at
        .windows(2)
        .map(|w| tail[(w[0] + mark.len()).min(w[1])..w[1]].iter().copied().filter(|c| !c.is_ascii_digit()).collect())
        .collect();
    let distinct: HashSet<&[u8]> = gaps.iter().map(Vec::as_slice).collect();
    distinct.len() * 2 <= gaps.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_exact_and_alternating_loops() {
        let exact = "(финал: «Да. ".repeat(12);
        assert!(has_repetition_loop(&exact));
        let alternating = "15 сек (David); 25 сек (David); ".repeat(12);
        assert!(has_repetition_loop(&alternating));
    }

    #[test]
    fn a_table_with_a_common_prefix_is_not_a_loop() {
        let names = ["up", "down", "left", "right", "enter", "escape", "space", "tab", "home", "end", "insert", "delete"];
        let map: String = names.iter().enumerate().map(|(i, n)| format!("  \"key_menu_case.KEY_MENU_CASE_{i}\": \"KEY_{n}\",\n")).collect();
        assert!(!has_repetition_loop(&map));
        let counted: String = (0..20).map(|i| format!("  \"key_menu_case.KEY_MENU_CASE_{i}\": \"KEY\",\n")).collect();
        assert!(has_repetition_loop(&counted));
    }

    #[test]
    fn ignores_normal_markdown_and_indented_code() {
        let md = "| 1 | INT. OFFICE — DAY | Ellen enters and checks the board. | Ellen | «Ready.» | 60 |\n".repeat(3);
        assert!(!has_repetition_loop(&md));
        let code = "\
            Stage::Original => 1,\n\
            Stage::Script => 2,\n\
            Stage::Facts => 3,\n\
            Stage::Assets => 4,\n\
            Stage::Voice => 5,\n\
            Stage::Plan => 6,\n\
            Stage::Shoot => 7,\n\
            Stage::Check => 8,\n\
            Stage::Cut => 9,\n\
            Stage::Done => 10,\n";
        assert!(!has_repetition_loop(code));
    }
}
