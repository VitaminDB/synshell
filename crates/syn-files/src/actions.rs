//! Команды: открыть, буфер обмена, удалить, переименовать, создать; меню
//! и сочетания клавиш — всё сводится к вызовам отсюда.

use std::path::{Path, PathBuf};

use synshell_common::{mime, xdg};
use syngui::prelude::*;
use syngui::data::ItemSelection;
use syngui::widgets::MenuItem;

use crate::loc::Location;
use crate::model::{Entry, SortKey};
use crate::ops::{self, Op};
use crate::state::{self, Clip, Dialog, Pane, ViewMode};
use crate::ui::icons;

// ---------------------------------------------------------------- запуск

/// Запустить команду оболочки отвязанно от окна.
pub fn spawn_shell(cmd: &str, cwd: Option<&Path>) {
    use std::os::unix::process::CommandExt;
    let mut c = std::process::Command::new("sh");
    c.arg("-c").arg(cmd);
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    match c.spawn() {
        // ждём в отдельном потоке: иначе завершившиеся программы копятся зомби, пока открыт проводник
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => state::toast_error(t!("Не удалось запустить: {e}", e = e)),
    }
}

fn terminal_cmd() -> String {
    let t = state::ctx().cfg.get_untracked().general.terminal.clone();
    if t.trim().is_empty() {
        "syn-terminal".into()
    } else {
        t
    }
}

pub fn launch(app: &xdg::DesktopEntry, files: &[PathBuf]) {
    let cwd = files.first().and_then(|f| f.parent()).map(Path::to_path_buf);
    for cmd in app.commands_for(files) {
        let cmd = if app.terminal { format!("{} -e {cmd}", terminal_cmd()) } else { cmd };
        spawn_shell(&cmd, cwd.as_deref());
    }
}

/// Открыть терминал в папке.
pub fn open_terminal(dir: &Path) {
    spawn_shell(&terminal_cmd(), Some(dir));
}

fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Чем запустить файл, если он программа или сценарий — независимо от
/// бита `x`: с ним — сам файл; ELF без него — через его загрузчик
/// (`PT_INTERP`); сценарий — интерпретатором из `#!` или по расширению.
/// `None` — файл не запускаемый.
pub fn runner(e: &Entry) -> Option<Vec<String>> {
    use std::io::Read;
    if e.is_dir || e.broken {
        return None;
    }
    let path = e.path.to_string_lossy().to_string();
    let mut head = [0u8; 256];
    let n = std::fs::File::open(&e.path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let head = &head[..n];
    let lname = e.name.to_lowercase();
    // программы Windows — через Wine (syn-wine)
    let ext = lname.rsplit_once('.').map(|(_, x)| x).unwrap_or("");
    if matches!(ext, "exe" | "com" | "scr") && head.starts_with(b"MZ") {
        return Some(vec!["wine".into(), path]);
    }
    match ext {
        "msi" => return Some(vec!["wine".into(), "msiexec".into(), "/i".into(), path]),
        "bat" | "cmd" => return Some(vec!["wine".into(), "cmd".into(), "/c".into(), path]),
        _ => {}
    }
    let elf = head.starts_with(b"\x7fELF") && !lname.contains(".so") && !lname.ends_with(".o") && !lname.ends_with(".ko");
    let shebang = head.starts_with(b"#!");
    let script_ext = ["sh", "bash", "zsh", "fish", "py", "pl", "rb", "lua", "js", "php", "tcl"]
        .iter()
        .any(|x| lname.rsplit_once('.').is_some_and(|(_, ext)| ext == *x));
    let script_mime = e.mime.contains("shellscript") || matches!(e.mime.as_str(), "text/x-python" | "text/x-python3" | "application/x-perl" | "text/x-perl" | "application/x-ruby" | "text/x-lua");
    let exec = e.mode & 0o111 != 0;
    if !(elf || shebang || script_ext || script_mime) {
        return None;
    }
    if exec {
        return Some(vec![path]);
    }
    if elf {
        return elf_interp(&e.path).map(|i| vec![i, path]);
    }
    let mut argv: Vec<String> = if shebang {
        let line = head[2..].split(|b| *b == b'\n').next().unwrap_or_default();
        String::from_utf8_lossy(line).split_whitespace().map(str::to_string).collect()
    } else {
        Vec::new()
    };
    if argv.is_empty() {
        let ext = lname.rsplit_once('.').map(|(_, x)| x).unwrap_or("");
        let prog = match ext {
            "py" => "python3",
            "pl" => "perl",
            "rb" => "ruby",
            "lua" => "lua",
            "js" => "node",
            "php" => "php",
            "tcl" => "tclsh",
            "zsh" => "zsh",
            "fish" => "fish",
            _ if Path::new("/usr/bin/bash").exists() || Path::new("/bin/bash").exists() => "bash",
            _ => "sh",
        };
        argv.push(prog.into());
    }
    argv.push(path);
    Some(argv)
}

/// Загрузчик динамического ELF (`PT_INTERP`): запускает файл без бита `x`.
fn elf_interp(path: &Path) -> Option<String> {
    let d = std::fs::read(path).ok()?;
    let b64 = *d.get(4)? == 2;
    let le = *d.get(5)? == 1;
    let u16_at = |o: usize| d.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) } as usize);
    let u32_at = |o: usize| d.get(o..o + 4).map(|b| { let a = [b[0], b[1], b[2], b[3]]; if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) } } as usize);
    let u64_at = |o: usize| d.get(o..o + 8).map(|b| { let a: [u8; 8] = b.try_into().unwrap(); if le { u64::from_le_bytes(a) } else { u64::from_be_bytes(a) } } as usize);
    let (phoff, phentsize, phnum) = if b64 { (u64_at(0x20)?, u16_at(0x36)?, u16_at(0x38)?) } else { (u32_at(0x1c)?, u16_at(0x2a)?, u16_at(0x2c)?) };
    for i in 0..phnum {
        let ph = phoff + i * phentsize;
        if u32_at(ph)? != 3 {
            continue;
        }
        let (off, size) = if b64 { (u64_at(ph + 8)?, u64_at(ph + 32)?) } else { (u32_at(ph + 4)?, u32_at(ph + 16)?) };
        let s = d.get(off..off + size)?;
        let s = String::from_utf8_lossy(s).trim_end_matches('\0').to_string();
        return (!s.is_empty()).then_some(s);
    }
    None
}

/// Запустить программу или сценарий без терминала, в его папке; `gpu` — на этой видеокарте
/// (переменные PRIME offload / Mesa), для программ, которые сами карту не выбирают.
pub fn run_detached(e: &Entry, gpu: Option<&syn_system::gpu::RenderGpu>) {
    use std::os::unix::process::CommandExt;
    let Some(argv) = runner(e) else { return };
    let mut c = std::process::Command::new(&argv[0]);
    c.args(&argv[1..]);
    if let Some(d) = e.path.parent() {
        c.current_dir(d);
    }
    if let Some(g) = gpu {
        c.envs(g.launch_env());
    }
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    match c.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            if let Some(g) = gpu {
                state::toast(t!("«{name}» запущен на {gpu}", name = e.name, gpu = g.name));
            }
        }
        Err(err) => state::toast_error(t!("Не удалось запустить «{name}»: {e}", name = e.name, e = err)),
    }
}

/// Видеокарты для «Запустить на видеокарте» (кэш: опрос sysfs и lspci на каждое меню не нужен).
pub fn render_gpus() -> Vec<syn_system::gpu::RenderGpu> {
    static CACHE: std::sync::OnceLock<Vec<syn_system::gpu::RenderGpu>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| syn_system::gpu::render_gpus(&syn_system::Sys::host())).clone()
}

/// Выполнить программу или сценарий в терминале; окно не закрывается,
/// пока не нажат Enter, — видно вывод и код выхода.
pub fn run_in_terminal(e: &Entry) {
    let Some(argv) = runner(e) else { return };
    let done = t!("[Код выхода {code}. Enter — закрыть]", code = "%d");
    let script = r#"m=$1; shift; "$@"; s=$?; printf "\n$m\n" "$s"; read r"#;
    let args: Vec<String> = argv.iter().map(|a| sq(a)).collect();
    let cmd = format!("{} -e sh -c {} sh {} {}", terminal_cmd(), sq(script), sq(&done), args.join(" "));
    spawn_shell(&cmd, e.path.parent());
}

/// Открыть запись: папку — в панели (или новой вкладке), файл — программой.
pub fn open_entry(p: Pane, e: &Entry, new_tab: bool) {
    // окно выбора портала: файл не открывается, а выбирается
    if crate::chooser::activate(p, e) {
        return;
    }
    if e.is_dir || crate::archive::browse(e) {
        let loc = Location::Dir(if e.is_dir { e.path.clone() } else { crate::archive::folder(&e.path) });
        if new_tab {
            state::new_tab(loc, false);
        } else {
            state::navigate(p, loc, true);
        }
        return;
    }
    if e.broken {
        state::toast_error(t!("Ссылка «{name}» ведёт в никуда", name = e.name));
        return;
    }
    open_files(&[e.path.clone()], &e.mime);
}

pub fn open_files(files: &[PathBuf], mime_type: &str) {
    // .desktop — запуск программы.
    if mime_type == "application/x-desktop" {
        for f in files {
            let id = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if let Some(app) = xdg::parse_desktop_file(f, id, &[]) {
                launch(&app, &[]);
            }
        }
        return;
    }
    // Исполняемые ELF — запускаем, как Проводник .exe.
    if matches!(mime_type, "application/x-executable" | "application/x-pie-executable")
        && files.iter().all(|f| std::fs::metadata(f).map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0).unwrap_or(false))
    {
        for f in files {
            spawn_shell(&format!("'{}'", f.to_string_lossy().replace('\'', "'\\''")), f.parent());
        }
        return;
    }
    // Картинки — встроенным просмотрщиком (листает всю папку, поэтому
    // хватает первой); другая программа — через «Открыть с помощью».
    if crate::viewer::handles(mime_type) {
        if let Some(f) = files.first() {
            crate::viewer::open(f);
        }
        return;
    }
    match mime::default_app(mime_type) {
        Some(app) => launch(&app, files),
        None => state::ctx().dialog.set(Some(Dialog::OpenWith { paths: files.to_vec(), mime: mime_type.to_string() })),
    }
}

/// Открыть выделенное (Enter): папки — первую в панели, остальные во вкладках;
/// файлы — группами по типу.
pub fn open_selected(p: Pane) {
    let sel = state::selected_entries(p);
    // Архивы — как папки (если так настроено).
    let (dirs, files): (Vec<Entry>, Vec<Entry>) = sel.into_iter().partition(|e| e.is_dir || crate::archive::browse(e));
    let mut by_mime: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for f in files {
        match by_mime.iter_mut().find(|(m, _)| *m == f.mime) {
            Some((_, v)) => v.push(f.path),
            None => by_mime.push((f.mime, vec![f.path])),
        }
    }
    for (m, v) in by_mime {
        open_files(&v, &m);
    }
    for (i, d) in dirs.iter().enumerate() {
        open_entry(p, d, i > 0);
    }
}

// ---------------------------------------------------------------- буфер

/// Положить пути в буфер (свой и системный: GNOME, KDE, uri-list, текст).
pub fn set_clipboard(paths: Vec<PathBuf>, cut: bool) {
    if paths.is_empty() {
        return;
    }
    let uris = syngui::clipboard::uri_list(&paths);
    let gnome = format!("{}\n{}", if cut { "cut" } else { "copy" }, uris.replace("\r\n", "\n"));
    let text = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
    let kde_cut: &[u8] = if cut { b"1" } else { b"0" };
    syngui::clipboard::copy_rich(
        &text,
        &[
            ("text/uri-list", uris.as_bytes()),
            ("x-special/gnome-copied-files", gnome.as_bytes()),
            ("application/x-kde-cutselection", kde_cut),
        ],
    );
    let n = paths.len();
    state::ctx().clip.set(Some(Clip { paths, cut }));
    state::toast(if cut {
        t!("Вырезано: {v}", v = crate::model::format_count(n as u32))
    } else {
        t!("Скопировано: {v}", v = crate::model::format_count(n as u32))
    });
}

/// Что сейчас в буфере: пути и «вырезано».
pub fn read_clipboard() -> Option<(Vec<PathBuf>, bool)> {
    let parse_uris = |s: &str| -> Vec<PathBuf> {
        s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(xdg::path_from_uri).collect()
    };
    if let Some((m, data)) = syngui::clipboard::paste_mime(&["x-special/gnome-copied-files", "text/uri-list"]) {
        let s = String::from_utf8_lossy(&data).to_string();
        if m == "x-special/gnome-copied-files" {
            let mut lines = s.lines();
            let cut = lines.next().map(|l| l.trim() == "cut").unwrap_or(false);
            let paths = parse_uris(&lines.collect::<Vec<_>>().join("\n"));
            return (!paths.is_empty()).then_some((paths, cut));
        }
        let paths = parse_uris(&s);
        let cut = syngui::clipboard::paste_mime(&["application/x-kde-cutselection"])
            .map(|(_, d)| d.first() == Some(&b'1'))
            .unwrap_or(false);
        return (!paths.is_empty()).then_some((paths, cut));
    }
    // Без Wayland data-control — свой буфер или текст с путями.
    if let Some(c) = state::ctx().clip.get_untracked() {
        return Some((c.paths, c.cut));
    }
    let text = syngui::clipboard::paste()?;
    let paths: Vec<PathBuf> = text
        .lines()
        .map(str::trim)
        .filter_map(|l| if l.starts_with("file://") { xdg::path_from_uri(l) } else { Some(PathBuf::from(l)) })
        .filter(|p| p.is_absolute() && p.exists())
        .collect();
    (!paths.is_empty()).then_some((paths, false))
}

pub fn can_paste() -> bool {
    state::ctx().clip.get_untracked().is_some()
        || syngui::clipboard::available_mimes().iter().any(|m| m == "text/uri-list" || m == "x-special/gnome-copied-files")
}

/// Запустить копирование, перемещение или распаковку. В том «iPhone — фото и
/// видео» файлы не кладём: iOS их там не покажет — спрашиваем, в папку какой
/// программы на «Документы на iPhone» положить.
pub fn start_into(op: Op) {
    if let Some(udid) = op.dest().and_then(synshell_common::drives::iphone_media_udid) {
        state::ctx().dialog.set(Some(Dialog::IphoneTarget { op, udid }));
        return;
    }
    ops::start(op);
}

pub fn paste_into(dir: &Path) {
    let Some((paths, cut)) = read_clipboard() else {
        state::toast(t!("Буфер обмена пуст"));
        return;
    };
    let op = if cut { Op::Move { srcs: paths, dest: dir.to_path_buf() } } else { Op::Copy { srcs: paths, dest: dir.to_path_buf() } };
    if cut {
        state::ctx().clip.set(None);
        syngui::clipboard::copy("");
    }
    start_into(op);
}

pub fn copy_paths_text(paths: &[PathBuf]) {
    if paths.is_empty() {
        state::toast(t!("Нечего копировать"));
        return;
    }
    let text = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
    syngui::clipboard::copy(&text);
    state::toast(if paths.len() == 1 { t!("Путь скопирован").to_string() } else { t!("Скопировано путей: {n}", n = paths.len()) });
}

// ---------------------------------------------------------------- удаление

pub fn trash_selected(p: Pane) {
    let paths = state::selected_paths(p);
    if paths.is_empty() {
        return;
    }
    if matches!(p.loc.get_untracked(), Location::Trash) {
        // Из корзины — только навсегда.
        state::ctx().dialog.set(Some(Dialog::ConfirmDelete { paths, permanent: true }));
        return;
    }
    if state::ctx().cfg.get_untracked().files.confirm_trash {
        state::ctx().dialog.set(Some(Dialog::ConfirmDelete { paths, permanent: false }));
        return;
    }
    let n = paths.len();
    ops::start(Op::Trash { srcs: paths });
    state::toast_undo(t!("В корзину: {v}", v = crate::model::format_count(n as u32)));
}

pub fn delete_selected(p: Pane) {
    let paths = state::selected_paths(p);
    if !paths.is_empty() {
        state::ctx().dialog.set(Some(Dialog::ConfirmDelete { paths, permanent: true }));
    }
}

pub fn undo() {
    match ops::undo() {
        None => state::toast(t!("Нечего отменять")),
        Some(Ok(t)) => {
            state::toast(t);
            state::reload_all();
        }
        Some(Err(e)) => state::toast_error(t!("Не удалось отменить: {e}", e = e)),
    }
}

// ---------------------------------------------------------------- создание и имена

pub fn start_rename(p: Pane) {
    let many = state::selected_entries(p);
    if many.len() > 1 {
        if many.iter().all(|e| e.trash.is_none()) {
            state::ctx().dialog.set(Some(Dialog::BatchRename { paths: many.iter().map(|e| e.path.clone()).collect() }));
        }
        return;
    }
    let sel = p.sel.get_untracked();
    let entries = p.entries.get_untracked();
    let i = sel.cursor.filter(|c| sel.is_selected(*c)).or_else(|| sel.selected.iter().next().copied());
    if let Some(e) = i.and_then(|i| entries.get(i)) {
        if e.trash.is_some() {
            return;
        }
        p.renaming.set(Some(e.path.clone()));
        if let Some(i) = i {
            state::scroll_to(p, i);
        }
    }
}

pub fn finish_rename(p: Pane, from: &Path, new_name: &str) {
    p.renaming.set(None);
    if ops::name_of(from) == new_name.trim() {
        return;
    }
    match ops::rename(from, new_name) {
        Ok(to) => {
            if let Some(dir) = to.parent() {
                state::select_later(p, to.clone());
                state::reload_dir(dir);
            }
        }
        Err(e) => state::toast_error(e),
    }
}

pub fn new_folder(p: Pane) {
    let Some(dir) = p.loc.get_untracked().dir().map(Path::to_path_buf) else { return };
    // Как в Проводнике: сразу создать «Новая папка» и включить переименование.
    match ops::new_folder(&dir, &t!("Новая папка")) {
        Ok(path) => after_create(p, path),
        Err(e) => state::toast_error(e),
    }
}

pub fn new_file(p: Pane, name: &str, content: &[u8]) {
    let Some(dir) = p.loc.get_untracked().dir().map(Path::to_path_buf) else { return };
    match ops::new_file(&dir, name, content) {
        Ok(path) => after_create(p, path),
        Err(e) => state::toast_error(e),
    }
}

fn after_create(p: Pane, path: PathBuf) {
    state::select_later(p, path.clone());
    p.renaming.set(Some(path.clone()));
    if let Some(d) = path.parent() {
        state::reload_dir(d);
    }
}

/// Шаблоны из `~/Templates` (XDG_TEMPLATES_DIR) для меню «Создать».
pub fn templates() -> Vec<PathBuf> {
    let dir = synshell_common::paths::user_dir_or_default("TEMPLATES");
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()).unwrap_or_default();
    v.sort();
    v
}

pub fn toggle_pin(path: &Path) {
    let cfg = state::ctx().cfg.get_untracked();
    let mut pinned = cfg.files.pinned.clone();
    let home = synshell_common::paths::home();
    let shown = match path.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    };
    let expanded: Vec<PathBuf> = pinned.iter().map(|p| synshell_common::paths::expand_tilde(p)).collect();
    if let Some(i) = expanded.iter().position(|p| p == path) {
        pinned.remove(i);
    } else {
        pinned.push(shown);
    }
    let arr: toml_edit::Array = pinned.iter().map(|s| s.as_str()).collect();
    if let Err(e) = synshell_common::config_edit::set_value(&["files", "pinned"], toml_edit::Value::Array(arr)) {
        state::toast_error(format!("config.toml: {e}"));
        return;
    }
    let mut c = (*cfg).clone();
    c.files.pinned = pinned;
    state::config_changed(c);
}

pub fn is_pinned(path: &Path) -> bool {
    state::ctx().cfg.get_untracked().files.pinned.iter().any(|p| synshell_common::paths::expand_tilde(p) == path)
}

/// Записать настройку `[files]` в config.toml.
pub fn save_setting(key: &str, v: impl Into<toml_edit::Value>) {
    if let Err(e) = synshell_common::config_edit::set_value(&["files", key], v.into()) {
        tracing::warn!("config.toml: {e}");
    }
}

/// Изменить настройку `[files]`: записать в config.toml и сразу применить.
pub fn set_files(key: &str, v: impl Into<toml_edit::Value>, f: impl FnOnce(&mut synshell_common::config::Files)) {
    save_setting(key, v);
    let mut c = (*state::ctx().cfg.get_untracked()).clone();
    f(&mut c.files);
    state::config_changed(c);
}

// ---------------------------------------------------------------- вид

pub fn toggle_preview() {
    let ctx = state::ctx();
    // Запомнится в файле сеанса при закрытии окна.
    ctx.preview.update(|v| *v = !*v);
}

pub fn toggle_sidebar() {
    let ctx = state::ctx();
    let v = !ctx.sidebar.get_untracked();
    ctx.sidebar.set(v);
    save_setting("sidebar", v);
}

/// Сортировать по `key` (без переключения направления, как у заголовка).
pub fn set_sort_key(p: Pane, key: SortKey) {
    let mut s = p.sort.get_untracked();
    s.key = key;
    p.sort.set(s);
    state::refilter(p);
    save_setting("sort_by", key.id());
}

pub fn set_view(p: Pane, v: ViewMode) {
    p.view.set(v);
    save_setting("view", v.id());
}

pub fn set_sort(p: Pane, key: SortKey) {
    let mut s = p.sort.get_untracked();
    if s.key == key {
        s.descending = !s.descending;
    } else {
        s.key = key;
        s.descending = matches!(key, SortKey::Modified | SortKey::Size);
    }
    p.sort.set(s);
    state::refilter(p);
    save_setting("sort_by", key.id());
    save_setting("sort_descending", s.descending);
}

pub fn toggle_hidden() {
    let ctx = state::ctx();
    let v = !ctx.show_hidden.get_untracked();
    ctx.show_hidden.set(v);
    state::refilter_all();
    save_setting("show_hidden", v);
    state::toast(if v { t!("Скрытые файлы показаны") } else { t!("Скрытые файлы спрятаны") });
}

/// Ступени размера значков для Ctrl+±/колеса и кнопок строки состояния.
pub const ZOOM_STEPS: [u32; 7] = [32, 48, 64, 96, 128, 192, 256];

pub fn zoom(p: Pane, dir: i32) {
    let cur = p.icon_size.get_untracked();
    let n = if dir > 0 {
        ZOOM_STEPS.iter().copied().find(|&s| s > cur).unwrap_or(256)
    } else {
        ZOOM_STEPS.iter().rev().copied().find(|&s| s < cur).unwrap_or(32)
    };
    set_icon_size(p, n);
    let ctx = state::ctx();
    ctx.zoom_rev.update(|r| *r += 1);
}

/// Размер значков (ползунок строки состояния — любой, кратный 8). Вид
/// переключается на «Значки»; в config.toml пишется с задержкой, чтобы
/// перетаскивание ползунка не переписывало файл на каждом шаге.
pub fn set_icon_size(p: Pane, n: u32) {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    static PENDING: AtomicU32 = AtomicU32::new(0);
    static SCHEDULED: AtomicBool = AtomicBool::new(false);
    let n = n.clamp(32, 256);
    if p.icon_size.get_untracked() != n {
        p.icon_size.set(n);
    }
    if p.view.get_untracked() != ViewMode::Icons {
        p.view.set(ViewMode::Icons);
        save_setting("view", ViewMode::Icons.id());
    }
    PENDING.store(n, Ordering::Relaxed);
    if !SCHEDULED.swap(true, Ordering::AcqRel) {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(600));
            SCHEDULED.store(false, Ordering::Release);
            save_setting("icon_size", PENDING.load(Ordering::Relaxed) as i64);
        });
    }
}

pub fn select_all(p: Pane) {
    let n = p.entries.get_untracked().len();
    p.sel.set(ItemSelection::all(n));
}

pub fn invert_selection(p: Pane) {
    let n = p.entries.get_untracked().len();
    let s = p.sel.get_untracked();
    p.sel.set(ItemSelection { selected: (0..n).filter(|i| !s.is_selected(*i)).collect(), cursor: s.cursor, anchor: None });
}

/// Переключить поиск по именам / по тексту; идущий поиск — повторить.
pub fn toggle_search_content(p: Pane) {
    let ctx = state::ctx();
    ctx.search_content.update(|v| *v = !*v);
    if let Location::Search { query, .. } = p.loc.get_untracked() {
        search(p, &query);
    }
}

/// Что отличается в двух списках: в каждом — чего нет в другом, и файлы
/// новее одноимённых напротив (при равном времени — разного размера, с
/// обеих сторон). Время сравнивается с допуском 2 с (FAT, копирование).
pub fn diff_entries(a: &[Entry], b: &[Entry]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    use std::collections::HashMap;
    let side = |x: &[Entry], y: &[Entry]| -> Vec<PathBuf> {
        let other: HashMap<&str, &Entry> = y.iter().map(|e| (e.name.as_str(), e)).collect();
        x.iter()
            .filter(|e| match other.get(e.name.as_str()) {
                None => true,
                Some(o) if e.is_dir || o.is_dir => e.is_dir != o.is_dir,
                Some(o) => e.mtime > o.mtime + 2 || ((e.mtime - o.mtime).abs() <= 2 && e.size != o.size),
            })
            .map(|e| e.path.clone())
            .collect()
    };
    (side(a, b), side(b, a))
}

/// «Сравнить папки»: в двух панелях выделить отличающееся.
pub fn compare_panes() {
    let t = state::tab();
    if !t.split.get_untracked() {
        state::toggle_split();
        state::toast(t!("Откройте во второй панели папку для сравнения"));
        return;
    }
    let [l, r] = t.panes;
    let (le, re) = (l.entries.get_untracked(), r.entries.get_untracked());
    let (a, b) = diff_entries(&le, &re);
    state::restore_selection(l, &a);
    state::restore_selection(r, &b);
    state::toast(if a.is_empty() && b.is_empty() {
        t!("Папки совпадают").to_string()
    } else {
        t!("Отличается: слева {v}, справа {v2}", v = a.len(), v2 = b.len())
    });
}

/// Поиск в текущей папке.
pub fn search(p: Pane, query: &str) {
    let q = query.trim();
    let loc = p.loc.get_untracked();
    let root = match &loc {
        Location::Search { root, .. } => root.clone(),
        Location::Dir(d) => d.clone(),
        Location::Trash => return,
    };
    if q.is_empty() {
        if matches!(loc, Location::Search { .. }) {
            state::navigate(p, Location::Dir(root), false);
        }
        return;
    }
    let push = !matches!(loc, Location::Search { .. });
    let content = state::ctx().search_content.get_untracked();
    state::navigate(p, Location::Search { root, query: q.to_string(), content }, push);
    p.loading.set(true);
}

// ---------------------------------------------------------------- меню

fn item(id: &str, label: &str, glyph: &str) -> MenuItem {
    MenuItem::new(id, label).icon(glyph)
}

fn check(id: &str, label: &str, on: bool) -> MenuItem {
    let m = MenuItem::new(id, label);
    if on {
        m.icon(icons::CHECK)
    } else {
        m
    }
}

pub fn view_menu(p: Pane) -> Vec<MenuItem> {
    let v = p.view.get_untracked();
    let ctx = state::ctx();
    vec![
        check("view:icons", &t!("Значки"), v == ViewMode::Icons).shortcut("Ctrl+1"),
        check("view:tiles", &t!("Плитка"), v == ViewMode::Tiles).shortcut("Ctrl+2"),
        check("view:list", &t!("Список"), v == ViewMode::List).shortcut("Ctrl+3"),
        check("view:details", &t!("Таблица"), v == ViewMode::Details).shortcut("Ctrl+4"),
        MenuItem::separator(),
        item("zoom:in", &t!("Крупнее"), icons::ZOOM_IN).shortcut("Ctrl++"),
        item("zoom:out", &t!("Мельче"), icons::ZOOM_OUT).shortcut("Ctrl+-"),
        MenuItem::separator(),
        check("hidden", &t!("Скрытые файлы"), ctx.show_hidden.get_untracked()).shortcut("Ctrl+H"),
        check("split", &t!("Две панели"), state::tab().split.get_untracked()).shortcut("F3"),
        check("sidebar", &t!("Панель навигации"), ctx.sidebar.get_untracked()).shortcut("F9"),
        check("preview", &t!("Панель просмотра"), ctx.preview.get_untracked()).shortcut("F11"),
        check("term", &t!("Терминал"), ctx.terminal.get_untracked()).shortcut("F12"),
    ]
}

pub fn sort_menu(p: Pane) -> Vec<MenuItem> {
    let s = p.sort.get_untracked();
    let mut v: Vec<MenuItem> = [SortKey::Name, SortKey::Modified, SortKey::Type, SortKey::Size]
        .iter()
        .map(|k| check(&format!("sort:{}", k.id()), &k.title(), s.key == *k))
        .collect();
    v.push(MenuItem::separator());
    v.push(check("sort:asc", &t!("По возрастанию"), !s.descending));
    v.push(check("sort:desc", &t!("По убыванию"), s.descending));
    v.push(MenuItem::separator());
    v.push(check("sort:folders", &t!("Папки сверху"), s.folders_first));
    v
}

pub fn new_menu() -> Vec<MenuItem> {
    let mut v = vec![
        item("new:folder", &t!("Папку"), icons::NEW_FOLDER).shortcut("Ctrl+Shift+N"),
        item("new:text", &t!("Текстовый документ"), icons::DOCUMENT),
        item("new:empty", &t!("Пустой файл"), icons::NEW_FILE),
    ];
    let t = templates();
    if !t.is_empty() {
        v.push(MenuItem::separator());
        for (i, p) in t.iter().enumerate().take(20) {
            let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            v.push(item(&format!("new:tpl:{i}"), &name, icons::FILE));
        }
    }
    v
}

/// Меню по правой кнопке: по выделенному (`on_item`) или по фону.
pub fn context_menu(p: Pane, on_item: bool) -> Vec<MenuItem> {
    let loc = p.loc.get_untracked();
    let in_trash = matches!(loc, Location::Trash);
    let sel = state::selected_entries(p);
    if !on_item || sel.is_empty() {
        let mut v = Vec::new();
        if in_trash {
            v.push(item("trash:empty", &t!("Очистить корзину"), icons::DELETE_FOREVER).disabled(crate::trash::is_empty()));
            v.push(MenuItem::separator());
        }
        v.push(MenuItem::new("menu:view", t!("Вид")).icon(icons::VIEW_TILES).children(view_menu(p)));
        v.push(MenuItem::new("menu:sort", t!("Сортировка")).icon(icons::SORT).children(sort_menu(p)));
        if loc.dir().is_some() {
            v.push(MenuItem::separator());
            v.push(MenuItem::new("menu:new", t!("Создать")).icon(icons::ADD).children(new_menu()));
            v.push(item("paste", &t!("Вставить"), icons::PASTE).shortcut("Ctrl+V").disabled(!can_paste()));
            v.push(item("undo", ops::undo_title().as_deref().unwrap_or(&t!("Отменить")), icons::UNDO).shortcut("Ctrl+Z").disabled(ops::undo_title().is_none()));
            v.push(MenuItem::separator());
            v.push(item("terminal", &t!("Открыть в терминале"), icons::TERMINAL).shortcut("Shift+F4"));
            if let Some(d) = loc.dir() {
                v.push(item("pin-here", &if is_pinned(d) { t!("Открепить от панели") } else { t!("Закрепить на панели") }, icons::PIN));
            }
            v.push(item("copy-path-here", &t!("Копировать путь"), icons::COPY_PATH));
        }
        v.push(MenuItem::separator());
        v.push(item("select-all", &t!("Выделить всё"), icons::SELECT_ALL).shortcut("Ctrl+A"));
        if loc.dir().is_some() {
            v.push(item("props-here", &t!("Свойства"), icons::INFO).shortcut("Alt+Enter"));
        }
        return v;
    }
    let one = sel.len() == 1;
    let first = &sel[0];
    let all_dirs = sel.iter().all(|e| e.is_dir);
    let mut v = Vec::new();
    if in_trash {
        v.push(item("trash:restore", &t!("Восстановить"), icons::RESTORE));
        v.push(item("delete", &t!("Удалить навсегда"), icons::DELETE_FOREVER).shortcut("Delete"));
        v.push(MenuItem::separator());
        v.push(item("props", &t!("Свойства"), icons::INFO).shortcut("Alt+Enter"));
        return v;
    }
    v.push(item("open", &t!("Открыть"), icons::OPEN).shortcut("Enter"));
    if loc.dir().is_some() && sel.iter().all(|e| runner(e).is_some()) {
        v.push(item("run", &t!("Запустить"), icons::PLAY));
        let gpus = render_gpus();
        if gpus.len() > 1 {
            let sub: Vec<MenuItem> = gpus
                .iter()
                .enumerate()
                .map(|(i, g)| {
                    let kind = if g.primary { t!("основная") } else { t!("дополнительная") };
                    item(&format!("run-gpu:{i}"), &format!("{} ({kind})", g.name), icons::GPU)
                })
                .collect();
            v.push(MenuItem::new("menu:run-gpu", t!("Запустить на видеокарте")).icon(icons::GPU).children(sub));
        }
        v.push(item("run-terminal", &t!("Выполнить в терминале"), icons::TERMINAL));
    }
    let archives = !all_dirs && sel.iter().all(|e| !e.is_dir && !e.broken && ops::is_archive(&e.mime, &e.name));
    if archives {
        if !sel.iter().all(crate::archive::browse) {
            v.push(item("open-archive", &t!("Открыть как папку"), icons::FOLDER));
        }
        v.push(item("open-tab", &t!("Открыть в новой вкладке"), icons::TAB));
    }
    if all_dirs {
        v.push(item("open-tab", &t!("Открыть в новой вкладке"), icons::TAB));
        if one {
            v.push(item("open-terminal", &t!("Открыть в терминале"), icons::TERMINAL));
        }
    } else if sel.iter().all(|e| e.mime == first.mime) {
        let apps = mime::apps_for(&first.mime);
        let mut sub: Vec<MenuItem> = apps
            .iter()
            .filter(|a| a.takes_files())
            .take(10)
            .enumerate()
            .map(|(i, a)| {
                let m = MenuItem::new(format!("with:{i}"), a.name.clone());
                m
            })
            .collect();
        if !sub.is_empty() {
            sub.push(MenuItem::separator());
        }
        sub.push(item("with:other", &t!("Выбрать другую программу…"), icons::OPEN_WITH));
        v.push(MenuItem::new("menu:with", t!("Открыть с помощью")).icon(icons::OPEN_WITH).children(sub));
    }
    v.push(MenuItem::separator());
    v.push(item("cut", &t!("Вырезать"), icons::CUT).shortcut("Ctrl+X"));
    v.push(item("copy", &t!("Копировать"), icons::COPY).shortcut("Ctrl+C"));
    if one && first.is_dir {
        v.push(item("paste-into", &t!("Вставить в папку"), icons::PASTE).disabled(!can_paste()));
    }
    v.push(item("copy-path", &if one { t!("Копировать путь") } else { t!("Копировать пути") }, icons::COPY_PATH).shortcut("Ctrl+Shift+C"));
    v.push(item("link", &t!("Создать ссылку"), icons::LINK));
    {
        let infos: Vec<crate::tags::Info> = sel.iter().map(|e| crate::tags::get(&e.path)).collect();
        let mut tags: Vec<MenuItem> = crate::tags::COLORS
            .iter()
            .map(|(n, c)| {
                let on = infos.iter().all(|i| i.tags.iter().any(|t| t == n));
                // Цветной кружок; стоит у всех выделенных — кружок с галочкой.
                MenuItem::new(format!("tag:{n}"), crate::tags::color_title(n))
                    .icon(if on { icons::CHECK_CIRCLE } else { icons::DOT })
                    .icon_color(Color::from_hex(c))
            })
            .collect();
        tags.push(MenuItem::separator());
        tags.push(item("tag:clear", &t!("Снять все метки"), icons::CLOSE).disabled(infos.iter().all(|i| i.tags.is_empty())));
        v.push(MenuItem::new("menu:tag", t!("Метка")).icon(icons::LABEL).children(tags));
        let stars = if one { infos[0].rating.div_ceil(2) } else { 0 };
        let mut rate: Vec<MenuItem> = (1..=5).map(|n| check(&format!("rate:{n}"), &"★".repeat(n as usize), stars == n)).collect();
        rate.push(MenuItem::separator());
        rate.push(item("rate:0", &t!("Без оценки"), icons::CLOSE));
        v.push(MenuItem::new("menu:rate", t!("Оценка")).icon(icons::STAR).children(rate));
    }
    if loc.dir().is_some() {
        v.push(MenuItem::separator());
        if sel.iter().all(|e| !e.is_dir && ops::is_archive(&e.mime, &e.name)) {
            v.push(item("extract-here", &t!("Извлечь сюда"), icons::UNARCHIVE));
            let to = if one { t!("Извлечь в «{v}»", v = ops::archive_stem(&first.path)) } else { t!("Извлечь каждый в свою папку") };
            v.push(item("extract-sub", &to, icons::UNARCHIVE));
        }
        if loc.dir().is_some_and(|d| crate::archive::root_of(d).is_none()) {
            let zip = if one { t!("Сжать в «{v}»", v = format!("{}.zip", zip_stem(first))) } else { t!("Сжать в ZIP") };
            v.push(item("compress", &zip, icons::ARCHIVE));
            v.push(item("airdrop-send", &t!("Отправить через AirDrop…"), "\u{E80D}"));
        }
    }
    v.push(MenuItem::separator());
    if one {
        v.push(item("rename", &t!("Переименовать"), icons::RENAME).shortcut("F2"));
    } else {
        v.push(item("rename-many", &t!("Переименовать…"), icons::RENAME).shortcut("F2"));
    }
    v.push(item("trash", &t!("Удалить в корзину"), icons::DELETE).shortcut("Delete"));
    v.push(item("delete", &t!("Удалить навсегда"), icons::DELETE_FOREVER).shortcut("Shift+Delete"));
    if one && first.is_dir {
        v.push(MenuItem::separator());
        v.push(item("pin", &if is_pinned(&first.path) { t!("Открепить от панели") } else { t!("Закрепить на панели") }, icons::PIN));
    }
    v.push(MenuItem::separator());
    v.push(item("props", &t!("Свойства"), icons::INFO).shortcut("Alt+Enter"));
    v
}

/// Извлечь весь архив можно: он лежит не внутри другого архива.
pub fn can_extract_archive(info: &crate::archive::Info) -> bool {
    info.source.parent().is_some_and(|d| crate::archive::root_of(d).is_none())
}

/// Извлечь весь архив рядом с ним (`subfolder` — в папку по его имени).
/// Зашифрованный — копированием из смонтированного (пароль уже у помощника),
/// иначе — bsdtar.
pub fn extract_archive(info: &crate::archive::Info, subfolder: bool) {
    let Some(parent) = info.source.parent().map(Path::to_path_buf) else { return };
    if info.locked {
        state::ctx().dialog.set(Some(state::Dialog::ArchivePassword { root: info.root.clone(), wrong: false }));
        return;
    }
    if !info.encrypted {
        start_into(ops::Op::Extract { archives: vec![info.source.clone()], dest: parent, subfolder });
        return;
    }
    let dest = if subfolder { ops::free_name(&parent.join(ops::archive_stem(&info.source))) } else { parent };
    if let Err(e) = std::fs::create_dir_all(&dest) {
        state::toast_error(format!("{}: {e}", dest.display()));
        return;
    }
    let srcs: Vec<PathBuf> = std::fs::read_dir(&info.root).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    if !srcs.is_empty() {
        start_into(ops::Op::Copy { srcs, dest });
    }
}

/// Имя архива для одного файла: без расширения (`отчёт.pdf` → `отчёт`).
fn zip_stem(e: &Entry) -> String {
    crate::rename::split_ext(&e.name, e.is_dir).0.to_string()
}

/// Метки и оценки поменяли — перерисовать; ошибку — показать.
fn marks_done(r: std::result::Result<(), String>) {
    if let Err(e) = r {
        state::toast_error(e);
    }
    state::ctx().marks_rev.update(|v| *v += 1);
}

/// Выполнить пункт меню или команду панели.
pub fn run(p: Pane, id: &str) {
    let ctx = state::ctx();
    let loc = p.loc.get_untracked();
    let dir = loc.dir().map(Path::to_path_buf);
    let sel = state::selected_entries(p);
    let paths: Vec<PathBuf> = sel.iter().map(|e| e.path.clone()).collect();
    match id {
        "open" => open_selected(p),
        "open-tab" => {
            for e in &sel {
                if e.is_dir {
                    state::new_tab(Location::Dir(e.path.clone()), false);
                } else if ops::is_archive(&e.mime, &e.name) {
                    state::new_tab(Location::Dir(crate::archive::folder(&e.path)), false);
                }
            }
        }
        "open-archive" => {
            for (i, e) in sel.iter().enumerate() {
                let loc = Location::Dir(crate::archive::folder(&e.path));
                if i == 0 {
                    state::navigate(p, loc, true);
                } else {
                    state::new_tab(loc, false);
                }
            }
        }
        "open-terminal" => {
            if let Some(e) = sel.first() {
                open_terminal(&e.path);
            }
        }
        "run" => {
            for e in &sel {
                run_detached(e, None);
            }
        }
        "run-terminal" => {
            for e in &sel {
                run_in_terminal(e);
            }
        }
        "terminal" => {
            if let Some(d) = &dir {
                open_terminal(d);
            }
        }
        "cut" => set_clipboard(paths, true),
        "copy" => set_clipboard(paths, false),
        "paste" => {
            if let Some(d) = &dir {
                paste_into(d);
            }
        }
        "paste-into" => {
            if let Some(e) = sel.first() {
                paste_into(&e.path);
            }
        }
        "copy-path" => copy_paths_text(&paths),
        "copy-path-here" => {
            if let Some(d) = &dir {
                copy_paths_text(std::slice::from_ref(d));
            }
        }
        "link" => {
            if let Some(d) = &dir {
                ops::start(Op::Link { srcs: paths, dest: d.clone() });
            }
        }
        "extract-here" | "extract-sub" => {
            if let Some(d) = &dir {
                start_into(Op::Extract { archives: paths, dest: d.clone(), subfolder: id == "extract-sub" });
            }
        }
        "compress" => {
            if let (Some(d), Some(f)) = (&dir, sel.first()) {
                let stem = if sel.len() == 1 { zip_stem(f) } else { d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| t!("Архив").into()) };
                let dest = ops::free_name(&d.join(format!("{stem}.zip")));
                ops::start(Op::Compress { srcs: paths, dest });
            }
        }
        "tag:clear" => marks_done(crate::tags::clear(&paths)),
        "rename" => start_rename(p),
        "rename-many" => ctx.dialog.set(Some(Dialog::BatchRename { paths })),
        "trash" => trash_selected(p),
        "delete" => delete_selected(p),
        "undo" => undo(),
        "pin" => {
            if let Some(e) = sel.first() {
                toggle_pin(&e.path);
            }
        }
        "pin-here" => {
            if let Some(d) = &dir {
                toggle_pin(d);
            }
        }
        "props" => ctx.dialog.set(Some(Dialog::Properties { paths })),
        "airdrop-send" => ctx.dialog.set(Some(Dialog::AirDropSend { paths })),
        "props-here" => {
            if let Some(d) = dir {
                ctx.dialog.set(Some(Dialog::Properties { paths: vec![d] }));
            }
        }
        "select-all" => select_all(p),
        "invert-selection" => invert_selection(p),
        "select-none" => p.sel.set(ItemSelection::default()),
        "trash:empty" => ctx.dialog.set(Some(Dialog::ConfirmEmptyTrash)),
        "trash:restore" => {
            ops::start(Op::Restore { files: paths });
        }
        "new:folder" => new_folder(p),
        "new:text" => new_file(p, &t!("Новый документ.txt"), b""),
        "new:empty" => new_file(p, &t!("Новый файл"), b""),
        "hidden" => toggle_hidden(),
        "split" => state::toggle_split(),
        "compare" => compare_panes(),
        "sidebar" => toggle_sidebar(),
        "preview" => toggle_preview(),
        "term" => crate::ui::termpanel::toggle(),
        "settings" => ctx.settings.set(true),
        "zoom:in" => zoom(p, 1),
        "zoom:out" => zoom(p, -1),
        "sort:asc" | "sort:desc" => {
            let mut s = p.sort.get_untracked();
            s.descending = id == "sort:desc";
            p.sort.set(s);
            state::refilter(p);
            save_setting("sort_descending", s.descending);
        }
        "sort:folders" => {
            let mut s = p.sort.get_untracked();
            s.folders_first = !s.folders_first;
            p.sort.set(s);
            state::refilter(p);
            save_setting("folders_first", s.folders_first);
        }
        "with:other" => {
            if let Some(f) = sel.first() {
                ctx.dialog.set(Some(Dialog::OpenWith { paths, mime: f.mime.clone() }));
            }
        }
        "refresh" => {
            state::load(p, Some(state::selected_paths(p)));
            state::osd(t!("Обновлено"));
        }
        "new-tab" => {
            state::new_tab(loc.clone(), true);
        }
        "sheet" => ctx.sheet.set(true),
        "new-menu" => {
            let at = syngui::input::last_press().unwrap_or_default();
            popup(p, new_menu(), at);
        }
        "back" => state::go_back(p),
        "forward" => state::go_forward(p),
        "up" => state::go_up(p),
        "home" => state::navigate(p, Location::Dir(synshell_common::paths::home()), true),
        _ => {
            if let Some(tag) = id.strip_prefix("tag:") {
                marks_done(crate::tags::toggle(&paths, tag));
            } else if let Some(n) = id.strip_prefix("rate:").and_then(|n| n.parse().ok()) {
                marks_done(crate::tags::set_stars(&paths, n));
            } else if let Some(v) = id.strip_prefix("view:") {
                set_view(p, ViewMode::parse(v));
            } else if let Some(k) = id.strip_prefix("sort:") {
                set_sort_key(p, SortKey::parse(k));
            } else if let Some(i) = id.strip_prefix("new:tpl:").and_then(|i| i.parse::<usize>().ok()) {
                if let Some(t) = templates().get(i) {
                    let content = std::fs::read(t).unwrap_or_default();
                    new_file(p, &ops::name_of(t), &content);
                }
            } else if let Some(i) = id.strip_prefix("run-gpu:").and_then(|i| i.parse::<usize>().ok()) {
                if let Some(g) = render_gpus().get(i) {
                    for e in &sel {
                        run_detached(e, Some(g));
                    }
                }
            } else if let Some(i) = id.strip_prefix("with:").and_then(|i| i.parse::<usize>().ok()) {
                if let Some(f) = sel.first() {
                    let apps: Vec<_> = mime::apps_for(&f.mime).into_iter().filter(|a| a.takes_files()).take(10).collect();
                    if let Some(a) = apps.get(i) {
                        launch(a, &paths);
                    }
                }
            }
        }
    }
}

/// Показать меню `items` в точке и выполнять выбранное для панели `p`.
pub fn popup(p: Pane, items: Vec<MenuItem>, at: Point) {
    let items = if state::is_phone() { phone_items(items) } else { items };
    state::show_menu(items, at, move |id| run(p, id));
}

/// Телефон: подменю у края узкого экрана неудобны — вид и сортировка
/// уходят в нижний лист, «Создать» и «Открыть с помощью» — отдельным шагом,
/// прочие подменю разворачиваются на месте. Сочетания клавиш не показываем.
fn phone_items(items: Vec<MenuItem>) -> Vec<MenuItem> {
    let mut v: Vec<MenuItem> = Vec::new();
    for mut it in items {
        it.shortcut = None;
        if it.children.is_empty() {
            v.push(it);
            continue;
        }
        match it.id.as_str() {
            "menu:view" | "menu:sort" => {
                if !v.iter().any(|m| m.id == "sheet") {
                    v.push(item("sheet", &t!("Вид и сортировка"), icons::TUNE));
                }
            }
            "menu:new" => v.push(item("new-menu", &t!("Создать…"), icons::ADD)),
            "menu:with" => v.push(item("with:other", &t!("Открыть с помощью…"), icons::OPEN_WITH)),
            _ => v.extend(phone_items(it.children)),
        }
    }
    v
}

// ---------------------------------------------------------------- клавиатура

/// Сочетания окна. `true` — обработано.
pub fn key(k: Key, m: Modifiers) -> bool {
    let ctx = state::ctx();
    let p = state::pane();
    let ctrl = m.ctrl && !m.alt;
    match k {
        Key::T if ctrl => {
            let loc = p.loc.get_untracked();
            state::new_tab(loc, true);
        }
        Key::W if ctrl => state::close_tab(ctx.cur.get_untracked()),
        Key::Tab if m.ctrl => {
            let n = ctx.tabs.get_untracked().len();
            let c = ctx.cur.get_untracked();
            ctx.cur.set(if m.shift { (c + n - 1) % n } else { (c + 1) % n });
        }
        Key::N if ctrl && m.shift => new_folder(p),
        Key::N if ctrl => {
            let dir = p.loc.get_untracked().address();
            let exe = synshell_common::paths::self_exe("synfiles");
            spawn_shell(&format!("'{}' '{}'", exe.display(), dir.replace('\'', "'\\''")), None);
        }
        Key::C if ctrl && m.shift => {
            // Ничего не выделено — путь открытой папки.
            let mut paths = state::selected_paths(p);
            if paths.is_empty() {
                paths.extend(p.loc.get_untracked().dir().map(Path::to_path_buf));
            }
            copy_paths_text(&paths)
        }
        Key::C if ctrl => set_clipboard(state::selected_paths(p), false),
        Key::X if ctrl => set_clipboard(state::selected_paths(p), true),
        Key::V if ctrl => run(p, "paste"),
        Key::Z if ctrl => undo(),
        Key::H if ctrl => toggle_hidden(),
        Key::L if ctrl => ctx.address_edit.set(true),
        Key::D if m.alt => ctx.address_edit.set(true),
        Key::F if ctrl => ctx.search_focus.update(|v| *v += 1),
        Key::I if ctrl && m.shift => invert_selection(p),
        Key::Num1 if ctrl => set_view(p, ViewMode::Icons),
        Key::Num2 if ctrl => set_view(p, ViewMode::Tiles),
        Key::Num3 if ctrl => set_view(p, ViewMode::List),
        Key::Num4 if ctrl => set_view(p, ViewMode::Details),
        Key::F2 => start_rename(p),
        Key::F3 => state::toggle_split(),
        Key::F4 if m.shift => run(p, "terminal"),
        Key::F4 => ctx.address_edit.set(true),
        Key::F5 => run(p, "refresh"),
        Key::F9 => toggle_sidebar(),
        Key::F11 => toggle_preview(),
        Key::F12 => crate::ui::termpanel::toggle(),
        Key::U if ctrl && m.shift && !state::is_phone() => crate::ui::usage::toggle(),
        Key::Delete if m.shift => delete_selected(p),
        Key::Delete => trash_selected(p),
        Key::Left if m.alt => state::go_back(p),
        Key::Right if m.alt => state::go_forward(p),
        Key::Up if m.alt => state::go_up(p),
        Key::Home if m.alt => run(p, "home"),
        Key::Enter if m.alt => run(p, "props"),
        Key::Backspace if !m.ctrl && !m.alt => state::go_back(p),
        _ => return false,
    }
    true
}

/// Ctrl + колесо / Ctrl+= и Ctrl+- приходят символами.
pub fn char_key(c: char, m: Modifiers) -> bool {
    if !m.ctrl {
        return false;
    }
    let p = state::pane();
    match c {
        '+' | '=' => zoom(p, 1),
        '-' => zoom(p, -1),
        ',' => state::ctx().settings.set(true),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_marks_missing_newer_and_resized() {
        let d = tempfile::tempdir().unwrap();
        let (l, r) = (d.path().join("l"), d.path().join("r"));
        for p in [&l, &r] {
            std::fs::create_dir_all(p.join("общая")).unwrap();
            for f in ["same", "newer", "size", "only"] {
                std::fs::write(p.join(f), "x").unwrap();
            }
        }
        std::fs::remove_file(r.join("only")).unwrap();
        let read = |p: &Path| {
            let mut v = crate::model::read_dir(p).unwrap();
            for e in &mut v {
                e.mtime = 1000;
            }
            v
        };
        let (mut a, mut b) = (read(&l), read(&r));
        a.iter_mut().find(|e| e.name == "newer").unwrap().mtime = 2000;
        b.iter_mut().find(|e| e.name == "size").unwrap().size = 5;
        let (x, y) = diff_entries(&a, &b);
        let names = |v: Vec<PathBuf>| {
            let mut n: Vec<String> = v.iter().map(|p| ops::name_of(p)).collect();
            n.sort();
            n
        };
        assert_eq!(names(x), ["newer", "only", "size"]);
        assert_eq!(names(y), ["size"]);
    }
}
