#[cfg(not(windows))]
fn main() {
    eprintln!("syn-wine-inspect — программа Windows: запускается через wine");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let target: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let title: String = std::env::args().nth(2).unwrap_or_default();
    match win::run(target, &title) {
        Ok(json) => println!("{json}"),
        Err(e) => {
            println!("{{\"ok\":false,\"error\":\"{}\"}}", win::esc(&e));
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub fn esc(s: &str) -> String {
        let mut o = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                '\t' => o.push_str("\\t"),
                c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
                c => o.push(c),
            }
        }
        o
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn class_of(h: HWND) -> String {
        let mut buf = [0u16; 256];
        let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    fn text_of(h: HWND) -> String {
        let mut buf = vec![0u16; 4096];
        let mut res: usize = 0;
        let ok = unsafe { SendMessageTimeoutW(h, WM_GETTEXT, buf.len() as WPARAM, buf.as_mut_ptr() as LPARAM, SMTO_ABORTIFHUNG, 300, &mut res) };
        if ok != 0 && res > 0 {
            return String::from_utf16_lossy(&buf[..res.min(buf.len())]);
        }
        let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    fn rect_of(h: HWND) -> RECT {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(h, &mut r) };
        r
    }

    fn client_screen_rect(h: HWND) -> RECT {
        let mut cr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetClientRect(h, &mut cr) };
        let mut tl = POINT { x: cr.left, y: cr.top };
        let mut br = POINT { x: cr.right, y: cr.bottom };
        unsafe {
            ClientToScreen(h, &mut tl);
            ClientToScreen(h, &mut br);
        }
        RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y }
    }

    fn role_of(h: HWND, class: &str) -> &'static str {
        let c = class.to_lowercase();
        let style = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32;
        if c == "button" || c.ends_with("button") || c == "tbutton" || c == "tbitbtn" || c == "tspeedbutton" {
            return match style & 0xF {
                2 | 3 | 5 | 6 => "checkbox",
                4 | 9 => "radiobutton",
                7 => "group",
                _ => "button",
            };
        }
        if c.contains("check") {
            "checkbox"
        } else if c.contains("radio") {
            "radiobutton"
        } else if c.contains("edit") || c.contains("memo") || c.contains("richedit") {
            "textfield"
        } else if c.contains("combo") {
            "combobox"
        } else if c.contains("listview") || c.contains("listbox") || c == "tlistbox" {
            "listbox"
        } else if c.contains("tree") {
            "tree"
        } else if c.contains("tab") {
            "tablist"
        } else if c.contains("status") {
            "statusbar"
        } else if c.contains("toolbar") {
            "toolbar"
        } else if c == "static" || c.contains("label") {
            "statictext"
        } else if c.contains("scrollbar") {
            "scrollbar"
        } else if c.contains("trackbar") || c.contains("slider") {
            "slider"
        } else if c.contains("progress") {
            "progressbar"
        } else {
            "window"
        }
    }

    struct Node {
        role: String,
        label: String,
        shortcut: String,
        class: String,
        rect: RECT,
        depth: u32,
        state: Vec<&'static str>,
    }

    fn json(n: &Node, id: usize) -> String {
        let r = n.rect;
        let mut s = format!(
            "{{\"id\":{id},\"depth\":{},\"role\":\"{}\",\"screen\":[{},{},{},{}],\"class\":\"{}\"",
            n.depth,
            n.role,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            esc(&n.class)
        );
        if !n.label.is_empty() {
            s.push_str(&format!(",\"label\":\"{}\"", esc(&n.label)));
        }
        if !n.shortcut.is_empty() {
            s.push_str(&format!(",\"shortcut\":\"{}\"", esc(&n.shortcut)));
        }
        if !n.state.is_empty() {
            s.push_str(&format!(",\"state\":\"{}\"", n.state.join(" ")));
        }
        s.push('}');
        s
    }

    fn menu_items(owner: HWND, menu: HMENU, depth: u32, cr: RECT, out: &mut Vec<Node>) {
        let count = unsafe { GetMenuItemCount(menu) };
        let mut cursor_x = cr.left;
        for i in 0..count.max(0) {
            let mut info: MENUITEMINFOW = unsafe { std::mem::zeroed() };
            info.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_SUBMENU;
            unsafe { GetMenuItemInfoW(menu, i as u32, 1, &mut info) };
            if info.fType & MFT_SEPARATOR != 0 {
                continue;
            }
            let mut buf = [0u16; 512];
            let n = unsafe { GetMenuStringW(menu, i as u32, buf.as_mut_ptr(), buf.len() as i32, MF_BYPOSITION) };
            let raw = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            let (label, shortcut) = match raw.split_once('\t') {
                Some((a, b)) => (a.to_string(), b.to_string()),
                None => (raw.clone(), String::new()),
            };
            let clean_label = label.replace('&', "");
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            unsafe { GetMenuItemRect(owner, menu, i as u32, &mut rect) };
            if (rect.right <= rect.left || rect.bottom <= rect.top) && !owner.is_null() {
                let mut mbi: MENUBARINFO = unsafe { std::mem::zeroed() };
                mbi.cbSize = std::mem::size_of::<MENUBARINFO>() as u32;
                if unsafe { GetMenuBarInfo(owner, OBJID_MENU, i + 1, &mut mbi) } != 0 {
                    rect = mbi.rcBar;
                }
            }
            if (rect.right <= rect.left || rect.bottom <= rect.top) && !owner.is_null() && cr.right > cr.left {
                let est_w = (clean_label.chars().count() as i32 * 8 + 16).clamp(36, 140);
                rect = RECT { left: cursor_x, top: cr.top - 20, right: cursor_x + est_w, bottom: cr.top };
                cursor_x += est_w;
            }
            let mut state = Vec::new();
            if info.fState & MFS_DISABLED != 0 {
                state.push("disabled");
            }
            if info.fState & MFS_CHECKED != 0 {
                state.push("checked");
            }
            if info.fState & MFS_HILITE != 0 {
                state.push("selected");
            }
            if !info.hSubMenu.is_null() {
                state.push("submenu");
            }
            out.push(Node { role: "menuitem".into(), label: clean_label, shortcut, class: String::new(), rect, depth, state });
        }
    }

    struct Cand {
        hwnd: HWND,
        title: String,
        class: String,
        rect: RECT,
    }

    struct Ctx {
        target: usize,
        found: HWND,
        popups: Vec<HWND>,
        cands: Vec<Cand>,
    }

    fn is_system_class(c: &str) -> bool {
        let l = c.to_lowercase();
        l == "#32768" || l == "progman" || l == "shell_traywnd" || l == "ime" || l == "msctfime ui" || l.starts_with("__wine") || l == "tooltips_class32"
    }

    unsafe extern "system" fn top(h: HWND, l: LPARAM) -> BOOL {
        let ctx = &mut *(l as *mut Ctx);
        let prop = wide("__wine_x11_whole_window");
        let x = GetPropW(h, prop.as_ptr()) as usize;
        if ctx.target != 0 && x == ctx.target {
            ctx.found = h;
        }
        let class = class_of(h);
        if class == "#32768" && IsWindowVisible(h) != 0 {
            ctx.popups.push(h);
        } else if IsWindowVisible(h) != 0 && !is_system_class(&class) {
            let rect = rect_of(h);
            let w = rect.right - rect.left;
            let hh = rect.bottom - rect.top;
            if w > 8 && hh > 8 {
                ctx.cands.push(Cand { hwnd: h, title: text_of(h), class, rect });
            }
        }
        1
    }

    unsafe extern "system" fn child(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l as *mut Vec<HWND>);
        v.push(h);
        1
    }

    fn pick_fallback(cands: &[Cand], want_title: &str) -> HWND {
        let wt = want_title.trim();
        let wtl = wt.to_lowercase();
        if !wt.is_empty() {
            if let Some(c) = cands.iter().find(|c| c.title == wt) {
                return c.hwnd;
            }
            if let Some(c) = cands.iter().find(|c| c.title.to_lowercase() == wtl) {
                return c.hwnd;
            }
            if let Some(c) = cands.iter().find(|c| {
                let tl = c.title.to_lowercase();
                !tl.is_empty() && (tl.contains(&wtl) || wtl.contains(&tl))
            }) {
                return c.hwnd;
            }
        }
        cands
            .iter()
            .filter(|c| !c.title.is_empty() || !c.class.is_empty())
            .max_by_key(|c| i64::from(c.rect.right - c.rect.left) * i64::from(c.rect.bottom - c.rect.top))
            .map(|c| c.hwnd)
            .unwrap_or(std::ptr::null_mut())
    }

    pub fn run(target: usize, want_title: &str) -> Result<String, String> {
        let mut ctx = Ctx { target, found: std::ptr::null_mut(), popups: Vec::new(), cands: Vec::new() };
        unsafe { EnumWindows(Some(top), &mut ctx as *mut Ctx as LPARAM) };
        let main = if !ctx.found.is_null() { ctx.found } else { pick_fallback(&ctx.cands, want_title) };
        if main.is_null() {
            return Err(format!("окно X11 {target} (заголовок «{want_title}») не найдено среди окон этого префикса Wine"));
        }
        let mut pid_main = 0u32;
        unsafe { GetWindowThreadProcessId(main, &mut pid_main) };
        let wr = rect_of(main);
        let cr = client_screen_rect(main);
        let title = text_of(main);
        let class = class_of(main);
        let mut nodes: Vec<Node> = Vec::new();
        nodes.push(Node { role: "window".into(), label: title.clone(), shortcut: String::new(), class: class.clone(), rect: wr, depth: 0, state: Vec::new() });
        if cr.right > cr.left && cr.bottom > cr.top {
            nodes.push(Node { role: "client".into(), label: format!("client {}x{}", cr.right - cr.left, cr.bottom - cr.top), shortcut: String::new(), class: class.clone(), rect: cr, depth: 1, state: Vec::new() });
        }
        let menu = unsafe { GetMenu(main) };
        if !menu.is_null() {
            menu_items(main, menu, 1, cr, &mut nodes);
        }
        let mut kids: Vec<HWND> = Vec::new();
        unsafe { EnumChildWindows(main, Some(child), &mut kids as *mut Vec<HWND> as LPARAM) };
        for h in kids {
            if unsafe { IsWindowVisible(h) } == 0 {
                continue;
            }
            let mut depth = 1;
            let mut p = unsafe { GetParent(h) };
            while !p.is_null() && p != main && depth < 30 {
                depth += 1;
                p = unsafe { GetParent(p) };
            }
            let kclass = class_of(h);
            let mut state = Vec::new();
            if unsafe { IsWindowEnabled(h) } == 0 {
                state.push("disabled");
            }
            let role = role_of(h, &kclass);
            if role == "checkbox" || role == "radiobutton" {
                let st = unsafe { SendMessageW(h, BM_GETCHECK, 0, 0) };
                if st == 1 {
                    state.push("checked");
                }
            }
            nodes.push(Node { role: role.into(), label: text_of(h).replace('&', ""), shortcut: String::new(), class: kclass, rect: rect_of(h), depth, state });
        }
        for p in ctx.popups {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(p, &mut pid) };
            if pid != pid_main {
                continue;
            }
            const MN_GETHMENU: u32 = 0x01E1;
            let hm = unsafe { SendMessageW(p, MN_GETHMENU, 0, 0) } as HMENU;
            if !hm.is_null() {
                nodes.push(Node { role: "menu".into(), label: String::new(), shortcut: String::new(), class: "#32768".into(), rect: rect_of(p), depth: 0, state: Vec::new() });
                menu_items(std::ptr::null_mut(), hm, 1, cr, &mut nodes);
            }
        }
        let mut s = format!(
            "{{\"ok\":true,\"window\":{{\"title\":\"{}\",\"class\":\"{}\",\"screen\":[{},{},{},{}],\"client\":[{},{},{},{}]}},\"nodes\":[",
            esc(&title),
            esc(&class),
            wr.left,
            wr.top,
            wr.right - wr.left,
            wr.bottom - wr.top,
            cr.left,
            cr.top,
            cr.right - cr.left,
            cr.bottom - cr.top
        );
        for (i, n) in nodes.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&json(n, i + 1));
        }
        s.push_str("]}");
        Ok(s)
    }
}
