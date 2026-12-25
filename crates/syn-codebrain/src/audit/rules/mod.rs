pub mod comments;
pub mod global_state;

pub use comments::count_rust_comments;

use std::path::Path;

use regex::Regex;

use crate::audit::PolicyViolation;
use crate::config::{ForbiddenPattern, RepoPolicy};
use crate::parse::cargo::CrateInfo;
use crate::parse::is_test_path;
use crate::store::StoredItem;

const STANDARD_ENV_VARS: &[&str] = &[
    "HOME",
    "PATH",
    "OUT_DIR",
    "SHELL",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "TMPDIR",
    "TEMP",
    "TMP",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "PWD",
    "TERM",
    "EDITOR",
    "VISUAL",
    "COLORTERM",
];

pub struct CompiledRules {
    pub patterns: Vec<(ForbiddenPattern, Regex)>,
    pub env_re: Regex,
}

impl CompiledRules {
    pub fn compile(policy: &RepoPolicy) -> Self {
        let patterns = policy
            .forbidden_patterns
            .iter()
            .filter_map(|p| Regex::new(&p.regex).ok().map(|re| (p.clone(), re)))
            .collect();
        let env_re = Regex::new(
            r#"\b(?:std::env::var_os|std::env::var|env::var_os|env::var|option_env!)\s*\(\s*"([^"]*)"#,
        )
        .unwrap();
        Self { patterns, env_re }
    }
}

pub struct FileCtx<'a> {
    pub abs: &'a Path,
    pub rel: &'a str,
    pub crate_name: &'a str,
    pub is_lib_crate: bool,
    pub src: &'a str,
    pub line_count: usize,
    pub items: &'a [StoredItem],
    pub subdirs_override: Option<usize>,
}

pub fn crate_dag_violations(crates: &[CrateInfo], policy: &RepoPolicy, crate_filter: Option<&str>) -> Vec<PolicyViolation> {
    let mut out = Vec::new();
    for c in crates.iter().filter(|c| crate_filter.is_none_or(|f| f == c.name)) {
        let Some(allowed) = policy.allowed_deps.get(&c.name) else { continue };
        for dep in c.workspace_deps.iter().filter(|d| !allowed.contains(d)) {
            out.push(PolicyViolation {
                severity: "error".into(),
                rule: "crate_dag".into(),
                file: format!("{}/Cargo.toml", c.rel_root),
                line: 1,
                message: format!("crate `{}` depends on `{dep}` which is not in allowed_deps", c.name),
            });
        }
    }
    out
}

pub fn rule_selected(name: &str, rules: &[String]) -> bool {
    rules.is_empty() || rules.iter().any(|r| r == name)
}

pub fn check_file_rules(
    f: &FileCtx<'_>,
    policy: &RepoPolicy,
    compiled: &CompiledRules,
    include_tests: bool,
    rules: &[String],
) -> Vec<PolicyViolation> {
    let (abs, rel, crate_name, src, line_count) = (f.abs, f.rel, f.crate_name, f.src, f.line_count);
    let mut violations = Vec::new();
    if is_test_path(rel) && !include_tests {
        return violations;
    }

    if rule_selected("max_fn_lines", rules) && policy.max_fn_lines > 0 {
        for it in f.items.iter().filter(|it| it.is_callable() && !it.is_test && it.lines() > policy.max_fn_lines) {
            violations.push(PolicyViolation {
                severity: "warning".into(),
                rule: "max_fn_lines".into(),
                file: rel.to_string(),
                line: it.start_line,
                message: format!("`{}` has {} lines (limit {})", it.qualified_name, it.lines(), policy.max_fn_lines),
            });
        }
    }

    if rule_selected("max_file_lines", rules) && policy.max_file_lines > 0 && line_count > policy.max_file_lines {
        violations.push(PolicyViolation {
            severity: "error".into(),
            rule: "max_file_lines".into(),
            file: rel.to_string(),
            line: line_count,
            message: format!("file has {line_count} lines (limit {})", policy.max_file_lines),
        });
    }

    if policy.enforce_folder_modules && rel.ends_with(".rs") {
        let fname = abs.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let in_src = rel.contains("/src/") || rel.starts_with("src/");
        if rule_selected("folder_module", rules) && in_src && !matches!(fname, "mod.rs" | "lib.rs" | "main.rs" | "build.rs") {
            violations.push(PolicyViolation {
                severity: "error".into(),
                rule: "folder_module".into(),
                file: rel.to_string(),
                line: 1,
                message: format!("flat module `{fname}` inside src/; use folder module `.../mod.rs`"),
            });
        }
        if rule_selected("bloated_mod_rs", rules) && fname == "mod.rs" && line_count > 350 {
            let subdirs = f
                .subdirs_override
                .unwrap_or_else(|| abs.parent().map(count_non_test_subdirs).unwrap_or(0));
            if subdirs > 0 {
                violations.push(PolicyViolation {
                    severity: "warning".into(),
                    rule: "bloated_mod_rs".into(),
                    file: rel.to_string(),
                    line: line_count,
                    message: format!("facade mod.rs has {line_count} lines alongside {subdirs} submodule dirs"),
                });
            }
        }
    }

    if rule_selected("global_mutable_state", rules)
        && (policy.forbid_global_mutable_state || !rules.is_empty())
    {
        violations.extend(global_state::check_global_mutable_state(rel, src, f.is_lib_crate, include_tests));
    }

    if rule_selected("forbid_comments", rules) && policy.forbid_comments && (rel.ends_with(".rs") || rel.ends_with(".cu")) {
        if let Some((first_line, count)) = count_rust_comments(src) {
            violations.push(PolicyViolation {
                severity: "warning".into(),
                rule: "forbid_comments".into(),
                file: rel.to_string(),
                line: first_line,
                message: format!("{count} comment line(s) found"),
            });
        }
    }

    if rule_selected("forbid_env_vars", rules) && policy.forbid_env_vars && rel.ends_with(".rs") {
        for (idx, line) in src.lines().enumerate() {
            for cap in compiled.env_re.captures_iter(line) {
                let var_name = cap.get(1).map(|m| m.as_str()).unwrap_or("");
                if is_standard_os_env(var_name) {
                    continue;
                }
                violations.push(PolicyViolation {
                    severity: "error".into(),
                    rule: "forbid_env_vars".into(),
                    file: rel.to_string(),
                    line: idx + 1,
                    message: format!("custom environment variable `{var_name}` read is forbidden by policy"),
                });
            }
        }
    }

    for (pat, re) in &compiled.patterns {
        if !rule_selected(&pat.name, rules) {
            continue;
        }
        if pat.allow_crates.iter().any(|c| c == crate_name)
            || pat.allow_paths.iter().any(|p| rel.starts_with(p))
        {
            continue;
        }
        for (idx, line) in src.lines().enumerate() {
            if re.is_match(line) {
                violations.push(PolicyViolation {
                    severity: "error".into(),
                    rule: pat.name.clone(),
                    file: rel.to_string(),
                    line: idx + 1,
                    message: if pat.message.is_empty() {
                        format!("matched forbidden pattern `{}`", pat.name)
                    } else {
                        pat.message.clone()
                    },
                });
            }
        }
    }

    violations
}

pub fn is_library_crate(repo_root: &Path, c: &CrateInfo) -> bool {
    let dir = if c.rel_root.is_empty() { repo_root.to_path_buf() } else { repo_root.join(&c.rel_root) };
    if dir.join("src/lib.rs").is_file() {
        return true;
    }
    std::fs::read_to_string(dir.join("Cargo.toml"))
        .ok()
        .and_then(|t| toml::from_str::<toml::Value>(&t).ok())
        .is_some_and(|v| v.get("lib").is_some())
}

fn count_non_test_subdirs(dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| {
            e.path().is_dir()
                && e.file_name()
                    .to_str()
                    .is_some_and(|n| n != "tests" && !n.starts_with('.'))
        })
        .count()
}

fn is_standard_os_env(name: &str) -> bool {
    STANDARD_ENV_VARS.contains(&name)
        || name.starts_with("CARGO_")
        || name.starts_with("RUST")
        || name.starts_with("XDG_")
}
