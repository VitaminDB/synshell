use serde::Deserialize;

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CountMode {
    #[default]
    Matches,
    Lines,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PatternsConfig {
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default = "default_true")]
    pub exclude_tests: bool,
    #[serde(default)]
    pub strip_cfg_test: bool,
    #[serde(default)]
    pub count_mode: CountMode,
    #[serde(default, rename = "rule")]
    pub rules: Vec<PatternRule>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct PatternRule {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub patterns: Vec<String>,
    #[serde(default)]
    pub exclude_matches: Vec<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub exclude_paths: Vec<String>,
    #[serde(default)]
    pub forbid_paths: Vec<String>,
}

pub fn strip_cfg_test_modules(src: &str) -> String {
    let lines: Vec<&str> = src.split('\n').collect();
    let n = lines.len();
    let mut blanked = vec![false; n];
    let mut i = 1usize;

    while i < n {
        if lines[i].trim() == "#[cfg(test)]" {
            let start = i;
            let mut j = i + 1;
            while j < n && (lines[j].trim().is_empty() || lines[j].trim().starts_with("#[")) {
                j += 1;
            }
            if j < n && is_inline_mod_header(lines[j]) {
                let mut end = j;
                let mut found = false;
                while end < n {
                    if lines[end] == "}" || (lines[end].starts_with('}') && lines[end].trim() == "}") {
                        found = true;
                        break;
                    }
                    end += 1;
                }
                if found {
                    for slot in &mut blanked[start..=end] {
                        *slot = true;
                    }
                    i = end + 1;
                    continue;
                }
            }
        }
        i += 1;
    }

    let mut out = String::with_capacity(src.len());
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if !blanked[idx] {
            out.push_str(line);
        }
    }
    out
}

fn is_inline_mod_header(line: &str) -> bool {
    let mut s = line;
    if let Some(rest) = s.strip_prefix("pub") {
        if let Some(after_paren) = rest.strip_prefix('(') {
            let Some(close) = after_paren.find(')') else { return false };
            s = after_paren[close + 1..].trim_start();
        } else if rest.starts_with(char::is_whitespace) {
            s = rest.trim_start();
        } else {
            return false;
        }
    }
    let Some(rest) = s.strip_prefix("mod") else { return false };
    if !rest.starts_with(char::is_whitespace) {
        return false;
    }
    let rest = rest.trim_start();
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if name_len == 0 {
        return false;
    }
    let after_name = rest[name_len..].trim_start();
    after_name.starts_with('{')
}
