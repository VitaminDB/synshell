use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Deserialize;
use syngui::prelude::*;
use syngui::widgets::*;

use crate::model::Entry;
use crate::state::{self, Pane};
use crate::ui::{boxed, icons, W};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Open,
    Save,
    SaveFiles,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<(u32, String)>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Request {
    pub mode: Mode,
    pub title: String,
    pub accept_label: String,
    pub multiple: bool,
    pub directory: bool,
    pub filters: Vec<Filter>,
    pub current_filter: Option<usize>,
    pub current_name: String,
    pub current_folder: String,
    pub files: Vec<String>,
}

static REQ: OnceLock<Request> = OnceLock::new();

thread_local! {
    static SIG: std::cell::Cell<Option<(RwSignal<usize>, RwSignal<String>, RwSignal<bool>)>> = const { std::cell::Cell::new(None) };
}

pub fn init(json: &str) -> std::result::Result<(), String> {
    let r: Request = serde_json::from_str(json).map_err(|e| t!("запрос выбора файлов: {e}", e = e))?;
    let _ = REQ.set(r);
    Ok(())
}

pub fn active() -> Option<&'static Request> {
    REQ.get()
}

fn sig() -> (RwSignal<usize>, RwSignal<String>, RwSignal<bool>) {
    SIG.with(|s| {
        if let Some(v) = s.get() {
            return v;
        }
        let r = active().cloned().unwrap_or_default();
        let v = (use_signal(r.current_filter.unwrap_or(0)), use_signal(r.current_name.clone()), use_signal(false));
        s.set(Some(v));
        v
    })
}

pub fn title() -> String {
    let Some(r) = active() else { return String::new() };
    if !r.title.is_empty() {
        return r.title.clone();
    }
    match (r.mode, r.directory) {
        (Mode::Open, true) => t!("Выбор папки").into(),
        (Mode::Open, false) if r.multiple => t!("Выбор файлов").into(),
        (Mode::Open, false) => t!("Выбор файла").into(),
        _ => t!("Сохранение").into(),
    }
}

pub fn start_dir() -> Option<PathBuf> {
    let r = active()?;
    let d = PathBuf::from(&r.current_folder);
    if !r.current_folder.is_empty() && d.is_dir() {
        return Some(d);
    }
    Some(synshell_common::paths::user_dir("DOCUMENTS").filter(|p| p.is_dir()).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))))
}

fn match_char_class(p: &[char], start: usize, ch: char) -> Option<(bool, usize)> {
    let mut i = start + 1;
    if i >= p.len() {
        return None;
    }
    let negate = matches!(p[i], '!' | '^');
    if negate {
        i += 1;
    }
    let first = i;
    let mut matched = false;
    while i < p.len() {
        if p[i] == ']' && i > first {
            return Some((if negate { !matched } else { matched }, i + 1));
        }
        let c = if p[i] == '\\' && i + 1 < p.len() {
            i += 1;
            p[i]
        } else {
            p[i]
        };
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            let mut end_idx = i + 2;
            let end_ch = if p[end_idx] == '\\' && end_idx + 1 < p.len() {
                end_idx += 1;
                p[end_idx]
            } else {
                p[end_idx]
            };
            if c <= ch && ch <= end_ch {
                matched = true;
            }
            i = end_idx + 1;
        } else {
            if c == ch {
                matched = true;
            }
            i += 1;
        }
    }
    None
}

fn glob_match(pat: &str, name: &str) -> bool {
    let p: Vec<char> = pat.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ni = 0usize;

    while ni < n.len() {
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    star_pi = Some(pi);
                    star_ni = ni;
                    pi += 1;
                    continue;
                }
                '?' => {
                    pi += 1;
                    ni += 1;
                    continue;
                }
                '[' => {
                    if let Some((ok, next_pi)) = match_char_class(&p, pi, n[ni]) {
                        if ok {
                            pi = next_pi;
                            ni += 1;
                            continue;
                        }
                    } else if n[ni] == '[' {
                        pi += 1;
                        ni += 1;
                        continue;
                    }
                }
                '\\' => {
                    let lit = if pi + 1 < p.len() {
                        pi + 1
                    } else {
                        pi
                    };
                    if p[lit] == n[ni] {
                        pi = lit + 1;
                        ni += 1;
                        continue;
                    }
                }
                c if c == n[ni] => {
                    pi += 1;
                    ni += 1;
                    continue;
                }
                _ => {}
            }
        }
        if let Some(sp) = star_pi {
            star_ni += 1;
            ni = star_ni;
            pi = sp + 1;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn mime_match(pat: &str, mime: &str) -> bool {
    let pat = pat.trim();
    if pat.is_empty() || pat == "*" || pat == "*/*" {
        return true;
    }
    if let Some(major) = pat.strip_suffix("/*") {
        if mime.split('/').next().is_some_and(|m| m.eq_ignore_ascii_case(major)) {
            return true;
        }
        return synshell_common::mime::ancestry(mime)
            .iter()
            .any(|a| a.split('/').next().is_some_and(|m| m.eq_ignore_ascii_case(major)));
    }
    if pat.eq_ignore_ascii_case(mime) {
        return true;
    }
    let pat_lower = pat.to_ascii_lowercase();
    let canonical = synshell_common::mime::ancestry(&pat_lower);
    let target = canonical.first().map(String::as_str).unwrap_or(&pat_lower);
    synshell_common::mime::is_a(mime, target)
}

pub fn visible(e: &Entry) -> bool {
    let Some(r) = active() else { return true };
    if e.is_dir {
        return true;
    }
    if r.directory {
        return false;
    }
    let idx = SIG.with(|s| s.get()).map(|s| s.0.get_untracked()).unwrap_or_else(|| r.current_filter.unwrap_or(0));
    let Some(f) = r.filters.get(idx) else { return true };
    if f.patterns.is_empty() {
        return true;
    }
    f.patterns.iter().any(|(k, p)| if *k == 1 { mime_match(p, &e.mime) } else { glob_match(p, &e.name) })
}

fn uri(p: &Path) -> String {
    let mut s = String::from("file://");
    for b in p.to_string_lossy().as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => s.push(*b as char),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

fn reply(json: String) -> ! {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{json}");
    let _ = o.flush();
    std::process::exit(0)
}

pub fn cancel() -> ! {
    reply("{\"response\":1}".into())
}

fn finish(paths: &[PathBuf]) -> ! {
    let uris: Vec<String> = paths.iter().map(|p| uri(p)).collect();
    let f = sig().0.get_untracked();
    reply(serde_json::json!({"response": 0, "uris": uris, "current_filter": f}).to_string())
}

fn current_dir(p: Pane) -> Option<PathBuf> {
    p.loc.get_untracked().dir().map(Path::to_path_buf)
}

pub fn activate(p: Pane, e: &Entry) -> bool {
    let Some(r) = active() else { return false };
    if e.is_dir {
        return false;
    }
    match r.mode {
        Mode::Open if !r.multiple => finish(&[e.path.clone()]),
        Mode::Open => {
            let Some(i) = p.entries.with_untracked(|v| v.iter().position(|x| x.path == e.path)) else { return true };
            let mut sel = p.sel.get_untracked();
            if !sel.selected.remove(&i) {
                sel.selected.insert(i);
            }
            sel.cursor = Some(i);
            p.sel.set(sel);
            true
        }
        _ => {
            sig().1.set(e.name.clone());
            sig().2.set(false);
            true
        }
    }
}

fn accept(p: Pane) {
    let Some(r) = active() else { return };
    let (_, name, confirm) = sig();
    let Some(dir) = current_dir(p) else {
        state::toast_error(t!("Выберите обычную папку"));
        return;
    };
    match r.mode {
        Mode::Open if r.directory => {
            let sel: Vec<PathBuf> = state::selected_entries(p).into_iter().filter(|e| e.is_dir).map(|e| e.path).collect();
            if sel.is_empty() {
                finish(&[dir])
            } else if r.multiple {
                finish(&sel)
            } else {
                finish(&sel[..1])
            }
        }
        Mode::Open => {
            let sel = state::selected_entries(p);
            let files: Vec<PathBuf> = sel.iter().filter(|e| !e.is_dir).map(|e| e.path.clone()).collect();
            if files.is_empty() {
                if let Some(d) = sel.iter().find(|e| e.is_dir) {
                    state::navigate(p, crate::loc::Location::Dir(d.path.clone()), true);
                } else {
                    state::toast(t!("Выберите файл"));
                }
                return;
            }
            if r.multiple {
                finish(&files)
            } else {
                finish(&files[..1])
            }
        }
        Mode::Save => {
            let n = name.get_untracked().trim().to_string();
            if n.is_empty() || n.contains('/') {
                state::toast_error(t!("Введите имя файла"));
                return;
            }
            let path = dir.join(&n);
            if path.is_dir() {
                state::navigate(p, crate::loc::Location::Dir(path), true);
                return;
            }
            if path.exists() && !confirm.get_untracked() {
                confirm.set(true);
                state::toast(t!("«{n}» уже есть — нажмите ещё раз, чтобы заменить", n = n));
                return;
            }
            finish(&[path])
        }
        Mode::SaveFiles => {
            let paths: Vec<PathBuf> = r.files.iter().map(|f| dir.join(f)).collect();
            if paths.is_empty() {
                finish(&[dir])
            } else {
                finish(&paths)
            }
        }
    }
}

fn accept_label(r: &Request) -> String {
    if !r.accept_label.is_empty() {
        return r.accept_label.replace('_', "");
    }
    match (r.mode, r.directory) {
        (Mode::Open, true) => t!("Выбрать").into(),
        (Mode::Open, false) => t!("Открыть").into(),
        _ => t!("Сохранить").into(),
    }
}

pub fn bar() -> W {
    let Some(r) = active() else { return boxed(Column::new()) };
    let fresh = SIG.with(|s| s.get()).is_none();
    let (filter, name, confirm) = sig();
    if fresh && !r.filters.is_empty() {
        run_on_main_thread(state::refilter_all);
    }
    let filters = Reactive::new(move || -> Vec<W> {
        let cur = filter.get();
        if r.filters.len() < 2 {
            return vec![];
        }
        let mut row = Flex::new().wrap().gap(6.0);
        for (i, f) in r.filters.iter().enumerate() {
            row = row.child(
                GestureDetector::new()
                    .on_click(move || {
                        filter.set(i);
                        state::refilter_all();
                    })
                    .child(DecoratedBox::new().class(if i == cur { "ch-chip ch-chip-on" } else { "ch-chip" }).child(Text::new(f.name.clone()).max_lines(1).class("ch-chip-text"))),
            );
        }
        vec![boxed(row)]
    });
    let info: W = match r.mode {
        Mode::Save => boxed(
            TextField::new()
                .text(name.get_untracked())
                .placeholder(t!("Имя файла"))
                .autofocus(true)
                .on_change(move |t: &str| {
                    name.set(t.to_string());
                    confirm.set(false);
                })
                .on_submit(move |_| accept(state::pane()))
                .class("ch-name"),
        ),
        Mode::SaveFiles => boxed(Text::new(t!("Файлов: {n} — выберите папку", n = r.files.len())).max_lines(2).class("ch-info")),
        Mode::Open => boxed(Reactive::new(move || -> Vec<W> {
            let p = state::tab_tracked().pane_tracked();
            let sel = state::selected_entries_tracked(p);
            let text = if r.directory {
                match sel.iter().find(|e| e.is_dir) {
                    Some(e) => t!("Папка: {name}", name = e.name),
                    None => t!("Папка: {v}", v = p.loc.get().title()),
                }
            } else {
                let files: Vec<&Entry> = sel.iter().filter(|e| !e.is_dir).collect();
                match files.len() {
                    0 if r.multiple => t!("Отметьте файлы").into(),
                    0 => t!("Коснитесь файла").into(),
                    1 => files[0].name.clone(),
                    n => t!("Выбрано файлов: {n}", n = n),
                }
            };
            vec![boxed(Text::new(text).max_lines(1).class("ch-info"))]
        })),
    };
    let label = accept_label(r);
    boxed(
        DecoratedBox::new().class("chooser-bar").child(
            Column::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(filters)
                .child(
                    Row::new()
                        .gap(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(DecoratedBox::new().class("grow").child(info))
                        .child(GestureDetector::new().on_click(|| cancel()).child(DecoratedBox::new().class("ch-btn").child(Text::new(t!("Отмена")).class("ch-btn-text"))))
                        .child(
                            GestureDetector::new().on_click(|| accept(state::pane())).child(
                                DecoratedBox::new().class("ch-btn ch-btn-main").child(
                                    Row::new()
                                        .gap(6.0)
                                        .cross_axis_alignment(CrossAxisAlignment::Center)
                                        .child(Icon::new(if r.mode == Mode::Open && !r.directory { icons::OPEN } else { icons::CHECK }).class("icon ch-btn-icon"))
                                        .child(Text::new(label.clone()).max_lines(1).class("ch-btn-text")),
                                ),
                            ),
                        ),
                ),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match("*.JPG", "photo.jpg"));
        assert!(glob_match("img_??.png", "IMG_01.png"));
        assert!(!glob_match("*.png", "a.jpg"));
        assert!(glob_match("*.[pP][nN][gG]", "elle_визитка_для_2gis.png"));
        assert!(glob_match("*.[pP][nN][gG]", "PHOTO.PNG"));
        assert!(!glob_match("*.[pP][nN][gG]", "photo.jpg"));
        assert!(glob_match("*.[hH][eE][iI][cC]", "20261109_093718.heic"));
        assert!(glob_match("file_[0-9].txt", "file_7.txt"));
        assert!(!glob_match("file_[0-9].txt", "file_a.txt"));
        assert!(glob_match("file_[!0-9].txt", "file_a.txt"));
        assert!(!glob_match("file_[!0-9].txt", "file_7.txt"));
        assert!(glob_match("a\\[1\\].txt", "a[1].txt"));
        assert!(mime_match("image/*", "image/jpeg"));
        assert!(!mime_match("image/*", "video/mp4"));
        assert!(mime_match("*/*", "application/pdf"));
        assert!(mime_match("*", "image/png"));
        assert!(mime_match("text/plain", "text/rust"));
    }

    #[test]
    fn uri_escapes() {
        assert_eq!(uri(Path::new("/home/u/Изображения/a b.jpg")), "file:///home/u/%D0%98%D0%B7%D0%BE%D0%B1%D1%80%D0%B0%D0%B6%D0%B5%D0%BD%D0%B8%D1%8F/a%20b.jpg");
    }

    #[test]
    fn request_parses() {
        let r: Request = serde_json::from_str(r#"{"mode":"save","current_name":"x.txt","filters":[{"name":"Картинки","patterns":[[1,"image/*"],[0,"*.png"]]}]}"#).unwrap();
        assert_eq!(r.mode, Mode::Save);
        assert_eq!(r.filters[0].patterns[1], (0, "*.png".to_string()));
    }
}
