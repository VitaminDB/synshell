//! Редактор раскладки печати нескольких картинок на листе (позиционирование и масштаб).
//!
//! Открывается поверх просмотрщика (`Ctrl+Shift+P` или кнопка в заголовке),
//! позволяет набрать несколько картинок (или несколько копий одной), разложить их
//! на одном или нескольких листах, перетаскивать мышкой, менять масштаб и поворот,
//! а затем передать готовые листы в стандартное окно печати [`syngui::print::PrintDialog`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use syngui::input::CursorIcon;
use syngui::overlay::{Portal, PortalAnchor};
use syngui::prelude::*;
use syngui::print::{paper, PageRange, PlacedImage, PrintDocument, PrintImage, PrintSettings, RectMm, Sheet};
use syngui::widgets::containers::Positioned;
use syngui::widgets::*;

use super::{prepare, ui, v, Item, Orientation, PrintDoc};
use crate::ui::{boxed, W};

/// Максимальная сторона предпросмотра листа на экране (логические px).
const SHEET_MAX_W: f32 = 460.0;
const SHEET_MAX_H: f32 = 540.0;
/// Порог прилипания к центру и полям листа, мм.
const SNAP_MM: f32 = 3.0;
/// Минимальная ширина картинки на листе, мм.
const MIN_ITEM_MM: f32 = 12.0;
/// Отступ между картинками при автораскладке, мм.
const AUTO_GAP_MM: f32 = 5.0;
/// Радиус захвата правого нижнего угла для масштабирования, px.
const HANDLE_HIT_PX: f32 = 16.0;
/// Сторона растра для предпросмотра картинки внутри редактора раскладки.
const EDITOR_PREVIEW_SIDE: u32 = 640;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Размещённая на листе картинка (координаты и ширина — в миллиметрах).
#[derive(Clone, PartialEq)]
pub struct PlacedItem {
    pub id: u64,
    pub item: Item,
    /// Соотношение сторон (ширина / высота) с учётом EXIF и `orient`.
    pub aspect: f32,
    pub x_mm: f32,
    pub y_mm: f32,
    pub width_mm: f32,
    pub orient: Orientation,
}

impl PlacedItem {
    pub fn height_mm(&self) -> f32 {
        self.width_mm / self.aspect.max(0.05)
    }
}

/// Один лист раскладки.
#[derive(Clone, PartialEq, Default)]
pub struct LayoutPage {
    pub items: Vec<PlacedItem>,
}

/// Состояние редактора раскладки печати.
#[derive(Clone, Copy)]
pub struct PrintLayout {
    pub open: RwSignal<bool>,
    pub paper: RwSignal<String>,
    pub landscape: RwSignal<bool>,
    pub margin_mm: RwSignal<f32>,
    pub pages: RwSignal<Vec<LayoutPage>>,
    pub page_idx: RwSignal<usize>,
    pub selected: RwSignal<Option<u64>>,
    /// (вертикальная линия по центру X, горизонтальная линия по центру Y).
    pub snap_guide: RwSignal<(bool, bool)>,
    pub rev: RwSignal<u64>,
}

impl PrintLayout {
    pub fn new() -> Self {
        Self {
            open: use_signal(false),
            paper: use_signal(paper::default_key().to_string()),
            landscape: use_signal(false),
            margin_mm: use_signal(5.0),
            pages: use_signal(Vec::new()),
            page_idx: use_signal(0),
            selected: use_signal(None),
            snap_guide: use_signal((false, false)),
            rev: use_signal(0),
        }
    }

    /// Размер текущего листа (ширина, высота) в миллиметрах.
    pub fn sheet_mm(&self) -> (f32, f32) {
        let key = self.paper.get();
        let landscape = self.landscape.get();
        sheet_dims_mm(&key, landscape)
    }

    pub fn sheet_mm_untracked(&self) -> (f32, f32) {
        let key = self.paper.get_untracked();
        let landscape = self.landscape.get_untracked();
        sheet_dims_mm(&key, landscape)
    }

    /// Открыть редактор: если листов ещё нет — создать лист с текущей картинкой.
    pub fn open_for_current(&self) {
        if self.pages.with_untracked(|p| p.is_empty()) {
            self.pages.set(vec![LayoutPage::default()]);
            self.page_idx.set(0);
            if let Some(it) = v().current_untracked() {
                let orient = v().orientation(&it.path);
                self.add_item(&it, orient);
            }
        }
        self.open.set(true);
    }

    /// Добавить картинку на текущий лист (со смещением, если на листе уже есть картинки).
    pub fn add_item(&self, it: &Item, orient: Orientation) {
        let (sw, sh) = self.sheet_mm_untracked();
        let m = self.margin_mm.get_untracked();
        let pw = (sw - 2.0 * m).max(20.0);
        let ph = (sh - 2.0 * m).max(20.0);
        let aspect = item_aspect(it, orient);

        // По умолчанию картинка занимает ~60% области печати (если лист пустой) или ~45% (если добавляется к другим).
        let existing = self.pages.with_untracked(|ps| ps.get(self.page_idx.get_untracked()).map(|p| p.items.len()).unwrap_or(0));
        let frac = if existing == 0 { 0.65 } else { 0.45 };
        let max_w = pw * frac;
        let max_h = ph * frac;
        let w = max_w.min(max_h * aspect).max(MIN_ITEM_MM);
        let h = w / aspect.max(0.05);

        let offset = (existing as f32 * 8.0) % (pw * 0.25).max(12.0);
        let x = (m + (pw - w) / 2.0 + offset).clamp(0.0, (sw - w).max(0.0));
        let y = (m + (ph - h) / 2.0 + offset).clamp(0.0, (sh - h).max(0.0));

        let placed = PlacedItem { id: next_id(), item: it.clone(), aspect, x_mm: x, y_mm: y, width_mm: w, orient };
        let id = placed.id;
        let pidx = self.page_idx.get_untracked();
        self.pages.update(|ps| {
            if ps.is_empty() {
                ps.push(LayoutPage::default());
            }
            let p = pidx.min(ps.len() - 1);
            ps[p].items.push(placed);
        });
        self.selected.set(Some(id));
    }

    /// Разложить все картинки папки по листам (по 4 на лист, если картинок больше 1).
    pub fn add_all_from_folder(&self) {
        let all = v().items.get_untracked();
        if all.is_empty() {
            return;
        }
        let orient_map = v().orient.get_untracked();
        let (sw, sh) = self.sheet_mm_untracked();
        let m = self.margin_mm.get_untracked();
        let per_page = if all.len() <= 1 {
            1
        } else if all.len() == 2 {
            2
        } else {
            4
        };
        let mut new_pages = Vec::new();
        for chunk in all.chunks(per_page) {
            let mut items: Vec<PlacedItem> = chunk
                .iter()
                .map(|it| {
                    let orient = orient_map.get(&it.path).copied().unwrap_or_default();
                    let aspect = item_aspect(it, orient);
                    PlacedItem { id: next_id(), item: it.clone(), aspect, x_mm: m, y_mm: m, width_mm: 60.0, orient }
                })
                .collect();
            arrange_grid(&mut items, sw, sh, m);
            new_pages.push(LayoutPage { items });
        }
        let first_id = new_pages.first().and_then(|p| p.items.first()).map(|x| x.id);
        self.pages.set(new_pages);
        self.page_idx.set(0);
        self.selected.set(first_id);
    }

    /// Изменить выбранную картинку на текущем листе.
    pub fn update_selected(&self, f: impl FnOnce(&mut PlacedItem)) {
        let Some(sel) = self.selected.get_untracked() else { return };
        let pidx = self.page_idx.get_untracked();
        self.pages.update(|ps| {
            if let Some(page) = ps.get_mut(pidx) {
                if let Some(it) = page.items.iter_mut().find(|x| x.id == sel) {
                    f(it);
                }
            }
        });
    }

    /// Обновить масштаб выбранной картинки относительно её центра.
    pub fn set_selected_width(&self, new_w: f32) {
        let (sw, _) = self.sheet_mm_untracked();
        let new_w = new_w.clamp(MIN_ITEM_MM, sw * 2.0);
        self.update_selected(|it| {
            let old_w = it.width_mm;
            let old_h = it.height_mm();
            it.width_mm = new_w;
            let new_h = it.height_mm();
            it.x_mm += (old_w - new_w) / 2.0;
            it.y_mm += (old_h - new_h) / 2.0;
        });
    }

    /// Удалить выбранную картинку с текущего листа.
    pub fn remove_selected(&self) {
        let Some(sel) = self.selected.get_untracked() else { return };
        let pidx = self.page_idx.get_untracked();
        let mut next_sel = None;
        self.pages.update(|ps| {
            if let Some(page) = ps.get_mut(pidx) {
                page.items.retain(|x| x.id != sel);
                next_sel = page.items.last().map(|x| x.id);
            }
        });
        self.selected.set(next_sel);
    }

    /// Дублировать выбранную картинку рядом.
    pub fn duplicate_selected(&self) {
        let Some(sel) = self.selected.get_untracked() else { return };
        let (sw, sh) = self.sheet_mm_untracked();
        let pidx = self.page_idx.get_untracked();
        let mut new_id = None;
        self.pages.update(|ps| {
            if let Some(page) = ps.get_mut(pidx) {
                if let Some(orig) = page.items.iter().find(|x| x.id == sel).cloned() {
                    let mut copy = orig;
                    copy.id = next_id();
                    copy.x_mm = (copy.x_mm + 10.0).min((sw - copy.width_mm).max(0.0));
                    copy.y_mm = (copy.y_mm + 10.0).min((sh - copy.height_mm()).max(0.0));
                    new_id = Some(copy.id);
                    page.items.push(copy);
                }
            }
        });
        if let Some(id) = new_id {
            self.selected.set(Some(id));
        }
    }

    /// Повернуть или отразить выбранную картинку.
    pub fn transform_selected(&self, f: impl FnOnce(&mut Orientation)) {
        self.update_selected(|it| {
            let old_cx = it.x_mm + it.width_mm / 2.0;
            let old_cy = it.y_mm + it.height_mm() / 2.0;
            let old_turns = it.orient.turns;
            f(&mut it.orient);
            if (it.orient.turns - old_turns).rem_euclid(2) != 0 {
                let old_h = it.height_mm();
                it.aspect = 1.0 / it.aspect.max(0.05);
                it.width_mm = old_h;
            }
            it.x_mm = old_cx - it.width_mm / 2.0;
            it.y_mm = old_cy - it.height_mm() / 2.0;
        });
    }

    /// Переместить выбранную картинку на передний (`front = true`) или задний план.
    pub fn reorder_selected(&self, front: bool) {
        let Some(sel) = self.selected.get_untracked() else { return };
        let pidx = self.page_idx.get_untracked();
        self.pages.update(|ps| {
            if let Some(page) = ps.get_mut(pidx) {
                if let Some(pos) = page.items.iter().position(|x| x.id == sel) {
                    let item = page.items.remove(pos);
                    if front {
                        page.items.push(item);
                    } else {
                        page.items.insert(0, item);
                    }
                }
            }
        });
    }

    /// Автораскладка картинок текущего листа.
    pub fn auto_arrange(&self, mode: ArrangeMode) {
        let (sw, sh) = self.sheet_mm_untracked();
        let m = self.margin_mm.get_untracked();
        let pidx = self.page_idx.get_untracked();
        self.pages.update(|ps| {
            if let Some(page) = ps.get_mut(pidx) {
                match mode {
                    ArrangeMode::Grid => arrange_grid(&mut page.items, sw, sh, m),
                    ArrangeMode::Row => arrange_line(&mut page.items, sw, sh, m, true),
                    ArrangeMode::Column => arrange_line(&mut page.items, sw, sh, m, false),
                }
            }
        });
    }

    /// Очистить текущий лист.
    pub fn clear_page(&self) {
        let pidx = self.page_idx.get_untracked();
        self.pages.update(|ps| {
            if let Some(page) = ps.get_mut(pidx) {
                page.items.clear();
            }
        });
        self.selected.set(None);
    }

    /// Добавить новый пустой лист и перейти на него.
    pub fn add_page(&self) {
        let mut new_idx = 0;
        self.pages.update(|ps| {
            ps.push(LayoutPage::default());
            new_idx = ps.len() - 1;
        });
        self.page_idx.set(new_idx);
        self.selected.set(None);
    }

    /// Удалить текущий лист (если листов больше 1).
    pub fn remove_page(&self) {
        let pidx = self.page_idx.get_untracked();
        let mut new_idx = 0;
        self.pages.update(|ps| {
            if ps.len() > 1 && pidx < ps.len() {
                ps.remove(pidx);
            }
            new_idx = pidx.min(ps.len().saturating_sub(1));
        });
        self.page_idx.set(new_idx);
        self.selected.set(None);
    }

    /// Открыть стандартный диалог печати с текущими листами раскладки.
    pub fn print_now(&self) {
        let pages: Vec<LayoutPage> = self.pages.with_untracked(|ps| ps.iter().filter(|p| !p.items.is_empty()).cloned().collect());
        if pages.is_empty() {
            v().flash(t!("Добавьте хотя бы одну картинку на лист"));
            return;
        }
        let (sw, sh) = self.sheet_mm_untracked();
        let landscape = self.landscape.get_untracked();
        let total_imgs: usize = pages.iter().map(|p| p.items.len()).sum();
        let title = if total_imgs == 1 {
            pages[0].items[0].item.name.clone()
        } else {
            t!("Раскладка ({n} картинок)", n = total_imgs).to_string()
        };
        let doc = LayoutDocument::new(title, sw, sh, landscape, pages);
        let viewer = v();
        let seq = viewer.print_doc.get_untracked().map(|d| d.0 + 1).unwrap_or(1);
        viewer.print_doc.set(Some(PrintDoc(seq, Arc::new(doc))));
        viewer.print_open.set(true);
    }
}

#[derive(Clone, Copy)]
pub enum ArrangeMode {
    Grid,
    Row,
    Column,
}

fn sheet_dims_mm(key: &str, landscape: bool) -> (f32, f32) {
    let (pw, ph) = paper::size_mm(key).unwrap_or((210.0, 297.0));
    if landscape {
        (pw.max(ph), pw.min(ph))
    } else {
        (pw.min(ph), pw.max(ph))
    }
}

/// Соотношение сторон (ш/в) картинки с учётом EXIF и пользовательского поворота.
fn item_aspect(it: &Item, orient: Orientation) -> f32 {
    if let Some(img) = editor_preview(it, orient) {
        return img.width as f32 / img.height.max(1) as f32;
    }
    if let Some(p) = prepare::get(it) {
        if p.natural.0 > 0 && p.natural.1 > 0 {
            let (turns, _, _) = ui::combine(&p, orient);
            let (w, h) = if turns.rem_euclid(2) != 0 { (p.natural.1, p.natural.0) } else { p.natural };
            return w as f32 / h.max(1) as f32;
        }
    }
    4.0 / 3.0
}

/// Разложить картинки сеткой внутри области печати.
pub fn arrange_grid(items: &mut [PlacedItem], sw: f32, sh: f32, margin: f32) {
    let n = items.len();
    if n == 0 {
        return;
    }
    let (cols, rows) = syngui::print::grid(n as u32, sw > sh);
    let pw = (sw - 2.0 * margin).max(10.0);
    let ph = (sh - 2.0 * margin).max(10.0);
    let gap = if n > 1 { AUTO_GAP_MM } else { 0.0 };
    let cw = (pw - gap * (cols - 1) as f32) / cols as f32;
    let ch = (ph - gap * (rows - 1) as f32) / rows as f32;
    for (k, it) in items.iter_mut().enumerate() {
        let (col, row) = (k as u32 % cols, k as u32 / cols);
        let cx = margin + col as f32 * (cw + gap);
        let cy = margin + row as f32 * (ch + gap);
        let a = it.aspect.max(0.05);
        let (w, h) = if a > cw / ch.max(0.01) { (cw, cw / a) } else { (ch * a, ch) };
        it.width_mm = w.max(MIN_ITEM_MM);
        it.x_mm = cx + (cw - w) / 2.0;
        it.y_mm = cy + (ch - h) / 2.0;
    }
}

/// Разложить картинки в один ряд (`horizontal = true`) или столбец.
pub fn arrange_line(items: &mut [PlacedItem], sw: f32, sh: f32, margin: f32, horizontal: bool) {
    let n = items.len();
    if n == 0 {
        return;
    }
    let pw = (sw - 2.0 * margin).max(10.0);
    let ph = (sh - 2.0 * margin).max(10.0);
    let gap = if n > 1 { AUTO_GAP_MM } else { 0.0 };
    let (cols, rows) = if horizontal { (n as u32, 1) } else { (1, n as u32) };
    let cw = (pw - gap * (cols - 1) as f32) / cols as f32;
    let ch = (ph - gap * (rows - 1) as f32) / rows as f32;
    for (k, it) in items.iter_mut().enumerate() {
        let cx = margin + if horizontal { k as f32 * (cw + gap) } else { 0.0 };
        let cy = margin + if horizontal { 0.0 } else { k as f32 * (ch + gap) };
        let a = it.aspect.max(0.05);
        let (w, h) = if a > cw / ch.max(0.01) { (cw, cw / a) } else { (ch * a, ch) };
        it.width_mm = w.max(MIN_ITEM_MM);
        it.x_mm = cx + (cw - w) / 2.0;
        it.y_mm = cy + (ch - h) / 2.0;
    }
}

/// Прилипание к полям и центру листа. Возвращает `(x, y, snap_center_x, snap_center_y)`.
pub fn snap_position(x: f32, y: f32, w: f32, h: f32, sw: f32, sh: f32, margin: f32) -> (f32, f32, bool, bool) {
    let mut rx = x;
    let mut ry = y;
    let mut cx_hit = false;
    let mut cy_hit = false;

    let center_x = (sw - w) / 2.0;
    let center_y = (sh - h) / 2.0;
    let right_x = sw - margin - w;
    let bottom_y = sh - margin - h;

    if (rx - center_x).abs() <= SNAP_MM {
        rx = center_x;
        cx_hit = true;
    } else if (rx - margin).abs() <= SNAP_MM {
        rx = margin;
    } else if (rx - right_x).abs() <= SNAP_MM {
        rx = right_x;
    }

    if (ry - center_y).abs() <= SNAP_MM {
        ry = center_y;
        cy_hit = true;
    } else if (ry - margin).abs() <= SNAP_MM {
        ry = margin;
    } else if (ry - bottom_y).abs() <= SNAP_MM {
        ry = bottom_y;
    }
    (rx, ry, cx_hit, cy_hit)
}

// ─────────────────────────────────────────────────────────────── кэш превью редактора

type PreviewKey = (PathBuf, i64, i32, bool, bool);

#[derive(Default)]
struct PreviewCache {
    ready: HashMap<PreviewKey, Option<PrintImage>>,
    busy: HashSet<PreviewKey>,
}

fn preview_cache() -> &'static Mutex<PreviewCache> {
    static C: OnceLock<Mutex<PreviewCache>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Получить уменьшенный растр картинки (с поворотом/отражением) для холста редактора.
fn editor_preview(it: &Item, orient: Orientation) -> Option<PrintImage> {
    let key: PreviewKey = (it.path.clone(), it.mtime, orient.turns.rem_euclid(4), orient.flip_h, orient.flip_v);
    let mut c = preview_cache().lock().unwrap();
    if let Some(res) = c.ready.get(&key) {
        return res.clone();
    }
    if c.busy.insert(key.clone()) {
        let it_c = it.clone();
        std::thread::Builder::new()
            .name("viewer-layout-preview".into())
            .spawn(move || {
                let img = prepare::print_image(&it_c, orient).ok().map(|im| im.shrink_to(EDITOR_PREVIEW_SIDE));
                let mut c = preview_cache().lock().unwrap();
                c.busy.remove(&key);
                c.ready.insert(key, img);
                drop(c);
                run_on_main_thread(|| {
                    v().layout.rev.update(|r| *r += 1);
                });
            })
            .ok();
    }
    None
}

// ─────────────────────────────────────────────────────────────── PrintDocument для печати

/// Готовая раскладка нескольких картинок для [`syngui::print::PrintDialog`].
pub struct LayoutDocument {
    title: String,
    width_mm: f32,
    height_mm: f32,
    landscape: bool,
    pages: Vec<LayoutPage>,
    cache: Mutex<HashMap<(PathBuf, i64, i32, bool, bool, u32), PrintImage>>,
}

impl LayoutDocument {
    pub fn new(title: String, width_mm: f32, height_mm: f32, landscape: bool, pages: Vec<LayoutPage>) -> Self {
        Self { title, width_mm, height_mm, landscape, pages, cache: Mutex::new(HashMap::new()) }
    }

    fn load_image(&self, placed: &PlacedItem, max_side: u32) -> std::result::Result<PrintImage, String> {
        let key = (
            placed.item.path.clone(),
            placed.item.mtime,
            placed.orient.turns.rem_euclid(4),
            placed.orient.flip_h,
            placed.orient.flip_v,
            max_side,
        );
        if let Some(img) = self.cache.lock().unwrap().get(&key).cloned() {
            return Ok(img);
        }
        let img = prepare::print_image(&placed.item, placed.orient)?.shrink_to(max_side.max(64));
        let mut c = self.cache.lock().unwrap();
        if c.len() > 64 {
            c.clear();
        }
        c.insert(key, img.clone());
        Ok(img)
    }
}

impl PrintDocument for LayoutDocument {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn len(&self) -> usize {
        self.pages.len()
    }
    fn default_range(&self) -> PageRange {
        PageRange::All
    }
    fn is_images(&self) -> bool {
        false
    }
    fn multi_per_sheet(&self) -> bool {
        false
    }
    fn prefers_landscape(&self, _items: &[usize]) -> bool {
        self.landscape
    }

    fn render(&self, items: &[usize], sheet: &Sheet, _settings: &PrintSettings, preview: Option<u32>) -> std::result::Result<Vec<PlacedImage>, String> {
        let Some(&page_idx) = items.first() else { return Ok(Vec::new()) };
        let Some(page) = self.pages.get(page_idx) else { return Ok(Vec::new()) };

        // Если в окне печати выбрана та же бумага — k = 1.0, смещение = 0; иначе вписываем лист по центру.
        let kx = sheet.width_mm / self.width_mm.max(1.0);
        let ky = sheet.height_mm / self.height_mm.max(1.0);
        let k = kx.min(ky);
        let ox = (sheet.width_mm - self.width_mm * k) / 2.0;
        let oy = (sheet.height_mm - self.height_mm * k) / 2.0;

        let mut out = Vec::with_capacity(page.items.len());
        for placed in &page.items {
            let rect = RectMm {
                x: ox + placed.x_mm * k,
                y: oy + placed.y_mm * k,
                w: placed.width_mm * k,
                h: placed.height_mm() * k,
            };
            let max_side = match preview {
                Some(side) => {
                    let need = (side as f32 * rect.w.max(rect.h) / sheet.width_mm.max(sheet.height_mm).max(1.0)).ceil() as u32;
                    need.clamp(64, 1024).next_power_of_two()
                }
                None => ((rect.w.max(rect.h) / 25.4 * 300.0).ceil() as u32).clamp(64, 8192),
            };
            let image = self.load_image(placed, max_side)?;
            out.push(PlacedImage { image, rect, clip: sheet.printable });
        }
        Ok(out)
    }
}

// ─────────────────────────────────────────────────────────────── клавиши в редакторе

pub fn on_key(key: Key, m: Modifiers) -> bool {
    let pl = v().layout;
    if !pl.open.get_untracked() {
        return false;
    }
    let step = if m.shift { 10.0 } else { 2.0 };
    match key {
        Key::Escape => pl.open.set(false),
        Key::P if m.ctrl => pl.print_now(),
        Key::Delete | Key::Backspace => pl.remove_selected(),
        Key::Left => pl.update_selected(|it| it.x_mm -= step),
        Key::Right => pl.update_selected(|it| it.x_mm += step),
        Key::Up => pl.update_selected(|it| it.y_mm -= step),
        Key::Down => pl.update_selected(|it| it.y_mm += step),
        Key::R if m.shift => pl.transform_selected(|o| o.turns -= 1),
        Key::R => pl.transform_selected(|o| o.turns += 1),
        Key::H => pl.transform_selected(|o| o.flip_h = !o.flip_h),
        Key::V => pl.transform_selected(|o| o.flip_v = !o.flip_v),
        _ => return false,
    }
    true
}

pub fn on_char(c: char) -> bool {
    let pl = v().layout;
    if !pl.open.get_untracked() {
        return false;
    }
    let (sw, _) = pl.sheet_mm_untracked();
    let margin = pl.margin_mm.get_untracked();
    let pw = (sw - 2.0 * margin).max(10.0);
    let delta = pw * 0.05;
    match c {
        '+' | '=' => {
            if let Some(cur_w) = selected_item_untracked(pl).map(|x| x.width_mm) {
                pl.set_selected_width(cur_w + delta);
            }
        }
        '-' | '_' => {
            if let Some(cur_w) = selected_item_untracked(pl).map(|x| x.width_mm) {
                pl.set_selected_width(cur_w - delta);
            }
        }
        _ => return false,
    }
    true
}

fn selected_item_untracked(pl: PrintLayout) -> Option<PlacedItem> {
    let sel = pl.selected.get_untracked()?;
    let pidx = pl.page_idx.get_untracked();
    pl.pages.with_untracked(|ps| ps.get(pidx).and_then(|p| p.items.iter().find(|x| x.id == sel).cloned()))
}

// ─────────────────────────────────────────────────────────────── UI редактора

mod glyph {
    pub const CLOSE: &str = "\u{e5cd}";
    pub const ADD: &str = "\u{e145}";
    pub const DELETE: &str = "\u{e872}";
    pub const PREV: &str = "\u{e5cb}";
    pub const NEXT: &str = "\u{e5cc}";
    pub const PRINT: &str = "\u{e8ad}";
    pub const ROTATE_LEFT: &str = "\u{e419}";
    pub const ROTATE_RIGHT: &str = "\u{e41a}";
    pub const FLIP_H: &str = "\u{e3e8}";
    pub const FLIP_V: &str = "\u{e8d5}";
    pub const COPY: &str = "\u{e14d}";
    pub const IMAGE: &str = "\u{e3f4}";
    pub const GRID: &str = "\u{e9b0}";
    pub const LAYERS_UP: &str = "\u{e5d8}";
    pub const LAYERS_DOWN: &str = "\u{e5db}";
    pub const CENTER: &str = "\u{e3b4}";
}

/// Слой редактора раскладки поверх просмотрщика.
pub fn layer() -> W {
    let pl = v().layout;
    let body = Column::new()
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .class("iv-pl-dialog")
        .child(header(pl))
        .child(
            DecoratedBox::new().class("grow").child(
                Row::new()
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .class("iv-pl-body")
                    .child(library_pane(pl))
                    .child(canvas_pane(pl))
                    .child(inspector_pane(pl)),
            ),
        )
        .child(footer(pl));

    boxed(
        Portal::new()
            .is_open(pl.open)
            .modal(true)
            .backdrop(true)
            .backdrop_color(Color::new(0.0, 0.0, 0.0, 0.55))
            .anchor(PortalAnchor::Center)
            .close_on_outside_click(false)
            .child(body),
    )
}

fn header(pl: PrintLayout) -> W {
    boxed(
        DecoratedBox::new().class("iv-pl-header").child(
            Row::new()
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .gap(10.0)
                .child(Icon::new(glyph::GRID).class("icon iv-pl-header-icon"))
                .child(DecoratedBox::new().class("grow").child(Text::new(t!("Печать нескольких картинок — раскладка")).class("iv-pl-title")))
                .child(ToolButton::new(glyph::CLOSE).tooltip(t!("Закрыть (Esc)")).on_click(move || pl.open.set(false)).class("iv-pl-close")),
        ),
    )
}

/// Левая панель: картинки папки для добавления на лист.
fn library_pane(pl: PrintLayout) -> W {
    let list = Reactive::new(move || -> Vec<W> {
        let viewer = v();
        let _ = viewer.rev.get();
        let all = viewer.items.get();
        let pages = pl.pages.get();

        // Считаем, сколько раз каждая картинка уже добавлена на листы.
        let mut counts: HashMap<PathBuf, usize> = HashMap::new();
        for p in &pages {
            for pi in &p.items {
                *counts.entry(pi.item.path.clone()).or_insert(0) += 1;
            }
        }

        let rows: Vec<W> = all
            .iter()
            .map(|it| {
                let it_click = it.clone();
                let count = counts.get(&it.path).copied().unwrap_or(0);
                let thumb_w: W = match ui::thumb(it) {
                    Some(p) => boxed(Image::new(p.to_string_lossy().to_string()).fit(ImageFit::Cover).placeholder(false).class("iv-pl-lib-thumb-img")),
                    None => boxed(Center::new().child(Icon::new(glyph::IMAGE).class("icon iv-pl-lib-thumb-icon"))),
                };
                let mut r = Row::new()
                    .gap(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().class("iv-pl-lib-thumb").child(thumb_w))
                    .child(DecoratedBox::new().class("grow").child(Text::new(it.name.clone()).elide(Elide::Middle).max_lines(1).class("iv-pl-lib-name")));
                if count > 0 {
                    r = r.child(DecoratedBox::new().class("iv-pl-badge").child(Text::new(format!("×{count}")).class("iv-pl-badge-text")));
                } else {
                    r = r.child(Icon::new(glyph::ADD).class("icon iv-pl-lib-add"));
                }
                boxed(
                    GestureDetector::new()
                        .cursor(CursorIcon::Pointer)
                        .on_click(move || {
                            let orient = v().orientation(&it_click.path);
                            pl.add_item(&it_click, orient);
                        })
                        .child(DecoratedBox::new().class(if count > 0 { "iv-pl-lib-item used" } else { "iv-pl-lib-item" }).child(r)),
                )
            })
            .collect();
        vec![boxed(Column::new().gap(4.0).cross_axis_alignment(CrossAxisAlignment::Stretch).children(rows))]
    });

    boxed(
        DecoratedBox::new().class("iv-pl-left").child(
            Column::new()
                .gap(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(Text::new(t!("Картинки папки")).class("iv-pl-section"))
                .child(Text::new(t!("Нажмите, чтобы добавить на лист")).class("iv-pl-note"))
                .child(
                    Row::new()
                        .gap(6.0)
                        .child(DecoratedBox::new().class("grow").child(Button::new(t!("Все на листы")).on_click(move || pl.add_all_from_folder()).class("iv-pl-small-btn")))
                        .child(Button::new(t!("Очистить")).on_click(move || pl.clear_page()).class("iv-pl-small-btn")),
                )
                .child(DecoratedBox::new().class("grow").child(ScrollView::new().vertical().child(list))),
        ),
    )
}

/// Состояние активного перетаскивания на листе.
#[derive(Clone, Copy, Default)]
enum DragMode {
    #[default]
    None,
    Move {
        id: u64,
        start_x: f32,
        start_y: f32,
    },
    Resize {
        id: u64,
        start_w: f32,
        aspect: f32,
    },
}

fn sheet_px_scale(sw: f32, sh: f32) -> (f32, f32, f32) {
    let k = (SHEET_MAX_W / sw.max(1.0)).min(SHEET_MAX_H / sh.max(1.0));
    (sw * k, sh * k, k)
}

/// Центральная панель: интерактивный лист бумаги + навигация по листам.
fn canvas_pane(pl: PrintLayout) -> W {
    let drag: Arc<Mutex<DragMode>> = Arc::new(Mutex::new(DragMode::None));
    let drag_down = drag.clone();
    let drag_move = drag.clone();
    let drag_end = drag.clone();

    // Внешний стабильный GestureDetector на листе (перестраивается только при смене формата/ориентации листа).
    let sheet_box = Reactive::new(move || -> Vec<W> {
        let (sw, sh) = pl.sheet_mm();
        let (pw, ph, _) = sheet_px_scale(sw, sh);
        let d_down = drag_down.clone();
        let d_move = drag_move.clone();
        let d_end = drag_end.clone();

        // Внутренности листа перестраиваются реактивно, а GestureDetector снаружи стабилен — захват мыши не теряется.
        let sheet_content = Reactive::new(move || -> Vec<W> {
            let _ = pl.rev.get();
            let (sw, sh) = pl.sheet_mm();
            let margin = pl.margin_mm.get();
            let (pw, ph, k) = sheet_px_scale(sw, sh);
            let pages = pl.pages.get();
            let pidx = pl.page_idx.get().min(pages.len().saturating_sub(1));
            let sel = pl.selected.get();
            let (guide_x, guide_y) = pl.snap_guide.get();

            let mut stack = Stack::new().fit(StackFit::Expand);

            // Рамка полей печати.
            if margin > 0.0 {
                let mpx = margin * k;
                stack = stack.child(
                    Positioned::new(DecoratedBox::new().class("iv-pl-margins"))
                        .at(mpx, mpx)
                        .dimensions((pw - 2.0 * mpx).max(1.0), (ph - 2.0 * mpx).max(1.0)),
                );
            }

            // Размещённые картинки.
            if let Some(page) = pages.get(pidx) {
                for placed in &page.items {
                    let x = placed.x_mm * k;
                    let y = placed.y_mm * k;
                    let w = (placed.width_mm * k).max(8.0);
                    let h = (placed.height_mm() * k).max(8.0);
                    let is_sel = sel == Some(placed.id);

                    let img_widget: W = if let Some(im) = editor_preview(&placed.item, placed.orient) {
                        let key = format!(
                            "pl:{}:{}:{}:{}:{}",
                            placed.item.path.display(),
                            placed.item.mtime,
                            placed.orient.turns.rem_euclid(4),
                            placed.orient.flip_h as u8,
                            placed.orient.flip_v as u8
                        );
                        boxed(Image::from_rgba_shared(key, im.width, im.height, im.rgba).fit(ImageFit::Fill).placeholder(false).class("iv-pl-img"))
                    } else if let Some(p) = ui::thumb(&placed.item) {
                        boxed(Image::new(p.to_string_lossy().to_string()).fit(ImageFit::Fill).placeholder(false).class("iv-pl-img"))
                    } else {
                        boxed(Center::new().child(Icon::new(glyph::IMAGE).class("icon iv-pl-lib-thumb-icon")))
                    };

                    let mut item_stack = Stack::new().fit(StackFit::Expand).child(img_widget);
                    if is_sel {
                        item_stack = item_stack.child(DecoratedBox::new().class("iv-pl-sel-frame"));
                        item_stack = item_stack.child(
                            Positioned::new(DecoratedBox::new().class("iv-pl-handle"))
                                .at((w - 12.0).max(0.0), (h - 12.0).max(0.0))
                                .dimensions(12.0, 12.0),
                        );
                    }

                    stack = stack.child(Positioned::new(item_stack).at(x, y).dimensions(w, h));
                }
                if page.items.is_empty() {
                    stack = stack.child(Center::new().child(Text::new(t!("Выберите картинки слева")).class("iv-pl-empty-hint")));
                }
            }

            // Направляющие центра при перетаскивании.
            if guide_x {
                stack = stack.child(Positioned::new(DecoratedBox::new().class("iv-pl-guide")).at(pw / 2.0, 0.0).dimensions(1.0, ph));
            }
            if guide_y {
                stack = stack.child(Positioned::new(DecoratedBox::new().class("iv-pl-guide")).at(0.0, ph / 2.0).dimensions(pw, 1.0));
            }

            vec![boxed(DecoratedBox::new().class("iv-pl-sheet").child(stack))]
        });

        let detector = GestureDetector::new()
            .pan_mouse(true)
            .cursor(CursorIcon::Grab)
            .on_press_with_bounds(move |pt, bounds| {
                let lx = pt.x - bounds.origin.x;
                let ly = pt.y - bounds.origin.y;
                let (sw, sh) = pl.sheet_mm_untracked();
                let (_, _, k) = sheet_px_scale(sw, sh);
                let pidx = pl.page_idx.get_untracked();
                let cur_sel = pl.selected.get_untracked();
                let pages = pl.pages.get_untracked();
                let Some(page) = pages.get(pidx) else { return };

                // 1. Сначала проверяем маркер ресайза у выбранной картинки.
                if let Some(sid) = cur_sel {
                    if let Some(it) = page.items.iter().find(|x| x.id == sid) {
                        let hx = (it.x_mm + it.width_mm) * k;
                        let hy = (it.y_mm + it.height_mm()) * k;
                        if (lx - hx).abs() <= HANDLE_HIT_PX && (ly - hy).abs() <= HANDLE_HIT_PX {
                            *d_down.lock().unwrap() = DragMode::Resize { id: it.id, start_w: it.width_mm, aspect: it.aspect };
                            return;
                        }
                    }
                }
                // 2. Иначе ищем картинку сверху вниз по Z-order.
                let mx = lx / k;
                let my = ly / k;
                if let Some(hit) = page.items.iter().rev().find(|it| {
                    mx >= it.x_mm && mx <= it.x_mm + it.width_mm && my >= it.y_mm && my <= it.y_mm + it.height_mm()
                }) {
                    pl.selected.set(Some(hit.id));
                    *d_down.lock().unwrap() = DragMode::Move { id: hit.id, start_x: hit.x_mm, start_y: hit.y_mm };
                } else {
                    pl.selected.set(None);
                    *d_down.lock().unwrap() = DragMode::None;
                }
            })
            .on_pan_update(move |u| {
                let mode = *d_move.lock().unwrap();
                let (sw, sh) = pl.sheet_mm_untracked();
                let margin = pl.margin_mm.get_untracked();
                let (_, _, k) = sheet_px_scale(sw, sh);
                let pidx = pl.page_idx.get_untracked();
                match mode {
                    DragMode::Move { id, start_x, start_y } => {
                        let raw_x = start_x + u.total.x / k;
                        let raw_y = start_y + u.total.y / k;
                        let mut guide = (false, false);
                        pl.pages.update(|ps| {
                            if let Some(page) = ps.get_mut(pidx) {
                                if let Some(it) = page.items.iter_mut().find(|x| x.id == id) {
                                    let (sx, sy, gx, gy) = snap_position(raw_x, raw_y, it.width_mm, it.height_mm(), sw, sh, margin);
                                    it.x_mm = sx;
                                    it.y_mm = sy;
                                    guide = (gx, gy);
                                }
                            }
                        });
                        pl.snap_guide.set(guide);
                    }
                    DragMode::Resize { id, start_w, aspect } => {
                        let dx = u.total.x / k;
                        let dy = u.total.y / k * aspect.max(0.05);
                        let delta = if dx.abs() >= dy.abs() { dx } else { dy };
                        let new_w = (start_w + delta).clamp(MIN_ITEM_MM, sw * 2.0);
                        pl.pages.update(|ps| {
                            if let Some(page) = ps.get_mut(pidx) {
                                if let Some(it) = page.items.iter_mut().find(|x| x.id == id) {
                                    it.width_mm = new_w;
                                }
                            }
                        });
                    }
                    DragMode::None => {}
                }
            })
            .on_pan_end(move |_| {
                *d_end.lock().unwrap() = DragMode::None;
                pl.snap_guide.set((false, false));
            })
            .child(sheet_content);

        vec![boxed(
            Column::new()
                .width(pw)
                .height(ph)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(DecoratedBox::new().class("grow iv-pl-sheet-frame").child(detector)),
        )]
    });

    let page_nav = Reactive::new(move || -> Vec<W> {
        let count = pl.pages.with(|p| p.len()).max(1);
        let idx = pl.page_idx.get().min(count - 1);
        vec![boxed(
            Row::new()
                .gap(6.0)
                .main_axis_alignment(MainAxisAlignment::Center)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .class("iv-pl-page-nav")
                .child(ToolButton::new(glyph::PREV).disabled(idx == 0).on_click(move || {
                    pl.page_idx.set(idx.saturating_sub(1));
                    pl.selected.set(None);
                }).class("iv-pl-nav-btn"))
                .child(Text::new(t!("Лист {i} из {n}", i = idx + 1, n = count)).class("iv-pl-page-label"))
                .child(ToolButton::new(glyph::NEXT).disabled(idx + 1 >= count).on_click(move || {
                    pl.page_idx.set((idx + 1).min(count - 1));
                    pl.selected.set(None);
                }).class("iv-pl-nav-btn"))
                .child(DecoratedBox::new().class("iv-tool-sep"))
                .child(Button::new(t!("+ Лист")).on_click(move || pl.add_page()).class("iv-pl-small-btn"))
                .child(
                    ToolButton::new(glyph::DELETE)
                        .tooltip(t!("Удалить лист"))
                        .disabled(count <= 1)
                        .on_click(move || pl.remove_page())
                        .class("iv-pl-nav-btn"),
                ),
        )]
    });

    boxed(
        DecoratedBox::new().class("grow iv-pl-center").child(
            Column::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(DecoratedBox::new().class("grow").child(Center::new().child(sheet_box)))
                .child(page_nav),
        ),
    )
}

/// Правая панель: параметры листа и свойства выбранной картинки.
fn inspector_pane(pl: PrintLayout) -> W {
    let sheet_controls = Reactive::new(move || -> Vec<W> {
        let cur_paper = pl.paper.get();
        let landscape = pl.landscape.get();
        let margin = pl.margin_mm.get();

        let paper_items: Vec<DropdownItem> = paper::PDF_SIZES
            .iter()
            .filter_map(|k| paper::paper(k, None))
            .map(|p| DropdownItem::new(p.key.clone(), p.full_label()))
            .collect();

        let dd = Dropdown::with_items(paper_items).selected(cur_paper).max_height(300.0).on_change(move |v: &str| {
            pl.paper.set(v.to_string());
        });

        let orient_seg = SegmentedButton::new(vec![t!("Книжная").to_string(), t!("Альбомная").to_string()])
            .selected(if landscape { 1 } else { 0 })
            .on_change(move |i| pl.landscape.set(i == 1));

        let margin_spin = SpinBox::new().range(0.0, 30.0).step(1.0).value(margin as f64).on_change(move |v: f64| {
            pl.margin_mm.set(v.clamp(0.0, 30.0) as f32);
        });

        vec![boxed(
            Column::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(Text::new(t!("Лист")).class("iv-pl-section"))
                .child(prop_row(&t!("Бумага"), dd))
                .child(prop_row(&t!("Ориентация"), orient_seg))
                .child(prop_row(&t!("Поля (мм)"), margin_spin))
                .child(
                    Row::new()
                        .gap(6.0)
                        .child(DecoratedBox::new().class("grow").child(Button::new(t!("Сетка")).on_click(move || pl.auto_arrange(ArrangeMode::Grid)).class("iv-pl-small-btn")))
                        .child(DecoratedBox::new().class("grow").child(Button::new(t!("В ряд")).on_click(move || pl.auto_arrange(ArrangeMode::Row)).class("iv-pl-small-btn")))
                        .child(DecoratedBox::new().class("grow").child(Button::new(t!("Столбец")).on_click(move || pl.auto_arrange(ArrangeMode::Column)).class("iv-pl-small-btn"))),
                ),
        )]
    });

    let item_controls = Reactive::new(move || -> Vec<W> {
        let sel = pl.selected.get();
        let pidx = pl.page_idx.get();
        let pages = pl.pages.get();
        let (sw, sh) = pl.sheet_mm();
        let margin = pl.margin_mm.get();
        let pw = (sw - 2.0 * margin).max(10.0);
        let ph = (sh - 2.0 * margin).max(10.0);

        let Some(it) = sel.and_then(|id| pages.get(pidx).and_then(|p| p.items.iter().find(|x| x.id == id).cloned())) else {
            return vec![boxed(
                Column::new()
                    .gap(6.0)
                    .child(Text::new(t!("Картинка")).class("iv-pl-section"))
                    .child(Text::new(t!("Выберите картинку на листе, чтобы изменить позицию, масштаб или поворот")).class("iv-pl-note")),
            )];
        };

        let w_mm = it.width_mm;
        let h_mm = it.height_mm();
        let pct = (w_mm / pw * 100.0).clamp(5.0, 200.0);
        let aspect = it.aspect;

        let scale_slider = Slider::new()
            .range(10.0, 150.0)
            .step(1.0)
            .value(pct.clamp(10.0, 150.0))
            .on_change(move |p: f32| {
                pl.set_selected_width(pw * p / 100.0);
            });

        let scale_spin = SpinBox::new().range(5.0, 200.0).step(5.0).value(pct.round() as f64).on_change(move |p: f64| {
            pl.set_selected_width(pw * p as f32 / 100.0);
        });

        let x_spin = SpinBox::new().range(-sw as f64, sw as f64).step(1.0).value(it.x_mm.round() as f64).on_change(move |nx: f64| {
            pl.update_selected(|x| x.x_mm = nx as f32);
        });
        let y_spin = SpinBox::new().range(-sh as f64, sh as f64).step(1.0).value(it.y_mm.round() as f64).on_change(move |ny: f64| {
            pl.update_selected(|x| x.y_mm = ny as f32);
        });

        let quick_pct = |label: &'static str, p: f32| -> W {
            boxed(Button::new(label).on_click(move || pl.set_selected_width(pw * p)).class("iv-pl-chip-btn"))
        };

        let fit_btn = Button::new(t!("Вписать")).on_click(move || {
            let w = pw.min(ph * aspect.max(0.05)).max(MIN_ITEM_MM);
            let h = w / aspect.max(0.05);
            pl.update_selected(|x| {
                x.width_mm = w;
                x.x_mm = margin + (pw - w) / 2.0;
                x.y_mm = margin + (ph - h) / 2.0;
            });
        }).class("iv-pl-chip-btn");

        let center_btn = ToolButton::new(glyph::CENTER)
            .tooltip(t!("По центру листа"))
            .on_click(move || {
                pl.update_selected(|x| {
                    x.x_mm = (sw - x.width_mm) / 2.0;
                    x.y_mm = (sh - x.height_mm()) / 2.0;
                });
            })
            .class("iv-pl-icon-btn");

        vec![boxed(
            Column::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(Text::new(t!("Выбранная картинка")).class("iv-pl-section"))
                .child(Text::new(format!("{} · {:.0} × {:.0} мм", it.item.name, w_mm, h_mm)).elide(Elide::Middle).max_lines(1).class("iv-pl-note"))
                .child(
                    Column::new()
                        .gap(6.0)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .child(Text::new(t!("Масштаб (% ширины)")).class("iv-pl-label"))
                        .child(scale_slider)
                        .child(scale_spin)
                        .child(
                            Row::new()
                                .gap(4.0)
                                .child(quick_pct("25%", 0.25))
                                .child(quick_pct("50%", 0.50))
                                .child(quick_pct("100%", 1.0))
                                .child(fit_btn),
                        ),
                )
                .child(
                    Row::new()
                        .gap(8.0)
                        .child(DecoratedBox::new().class("grow").child(prop_row("X (мм)", x_spin)))
                        .child(DecoratedBox::new().class("grow").child(prop_row("Y (мм)", y_spin))),
                )
                .child(
                    Row::new()
                        .gap(4.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(center_btn)
                        .child(ToolButton::new(glyph::ROTATE_LEFT).tooltip(t!("Повернуть влево")).on_click(move || pl.transform_selected(|o| o.turns -= 1)).class("iv-pl-icon-btn"))
                        .child(ToolButton::new(glyph::ROTATE_RIGHT).tooltip(t!("Повернуть вправо")).on_click(move || pl.transform_selected(|o| o.turns += 1)).class("iv-pl-icon-btn"))
                        .child(ToolButton::new(glyph::FLIP_H).tooltip(t!("Отразить по горизонтали")).on_click(move || pl.transform_selected(|o| o.flip_h = !o.flip_h)).class("iv-pl-icon-btn"))
                        .child(ToolButton::new(glyph::FLIP_V).tooltip(t!("Отразить по вертикали")).on_click(move || pl.transform_selected(|o| o.flip_v = !o.flip_v)).class("iv-pl-icon-btn")),
                )
                .child(
                    Row::new()
                        .gap(4.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(ToolButton::new(glyph::LAYERS_UP).tooltip(t!("На передний план")).on_click(move || pl.reorder_selected(true)).class("iv-pl-icon-btn"))
                        .child(ToolButton::new(glyph::LAYERS_DOWN).tooltip(t!("На задний план")).on_click(move || pl.reorder_selected(false)).class("iv-pl-icon-btn"))
                        .child(ToolButton::new(glyph::COPY).tooltip(t!("Дублировать")).on_click(move || pl.duplicate_selected()).class("iv-pl-icon-btn"))
                        .child(DecoratedBox::new().class("grow"))
                        .child(ToolButton::new(glyph::DELETE).tooltip(t!("Убрать с листа (Del)")).on_click(move || pl.remove_selected()).class("iv-pl-icon-btn danger")),
                ),
        )]
    });

    boxed(
        DecoratedBox::new().class("iv-pl-right").child(
            ScrollView::new().vertical().child(
                Column::new()
                    .gap(16.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .class("iv-pl-right-inner")
                    .child(sheet_controls)
                    .child(DecoratedBox::new().class("iv-pl-divider"))
                    .child(item_controls),
            ),
        ),
    )
}

fn prop_row<M>(label: &str, control: impl IntoWidget<M>) -> W {
    boxed(
        Column::new()
            .gap(4.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new(label).class("iv-pl-label"))
            .child(control),
    )
}

fn footer(pl: PrintLayout) -> W {
    let summary = Reactive::new(move || -> Vec<W> {
        let pages = pl.pages.get();
        let non_empty = pages.iter().filter(|p| !p.items.is_empty()).count();
        let imgs: usize = pages.iter().map(|p| p.items.len()).sum();
        let (sw, sh) = pl.sheet_mm();
        let text = t!("Листов: {p} · Картинок: {n} · {w}×{h} мм", p = non_empty, n = imgs, w = sw.round() as i32, h = sh.round() as i32);
        vec![boxed(Text::new(text).class("iv-pl-summary"))]
    });

    boxed(
        DecoratedBox::new().class("iv-pl-footer").child(
            Row::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(DecoratedBox::new().class("grow").child(summary))
                .child(Button::new(t!("Закрыть")).on_click(move || pl.open.set(false)).class("iv-pl-btn"))
                .child(
                    Button::new(t!("Печать…"))
                        .icon(glyph::PRINT)
                        .on_click(move || pl.print_now())
                        .class("iv-pl-btn primary"),
                ),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_item(name: &str, aspect: f32) -> PlacedItem {
        PlacedItem {
            id: next_id(),
            item: Item { path: PathBuf::from(name), name: name.into(), mime: "image/png".into(), size: 100, mtime: 0 },
            aspect,
            x_mm: 0.0,
            y_mm: 0.0,
            width_mm: 50.0,
            orient: Orientation::default(),
        }
    }

    #[test]
    fn grid_arranges_four_items_inside_margins() {
        let mut items = vec![dummy_item("1.png", 1.5), dummy_item("2.png", 1.0), dummy_item("3.png", 0.75), dummy_item("4.png", 2.0)];
        arrange_grid(&mut items, 210.0, 297.0, 10.0);
        for it in &items {
            assert!(it.x_mm >= 9.9 && it.y_mm >= 9.9);
            assert!(it.x_mm + it.width_mm <= 200.1);
            assert!(it.y_mm + it.height_mm() <= 287.1);
        }
        // Первая и вторая не пересекаются по X.
        assert!(items[0].x_mm + items[0].width_mm < items[1].x_mm + 0.1);
        // Первая и третья не пересекаются по Y.
        assert!(items[0].y_mm + items[0].height_mm() < items[2].y_mm + 0.1);
    }

    #[test]
    fn snap_hits_center_and_margin() {
        let (x, y, gx, gy) = snap_position(56.0, 100.0, 100.0, 97.0, 210.0, 297.0, 5.0);
        assert!(gx && gy);
        assert!((x - 55.0).abs() < 0.01);
        assert!((y - 100.0).abs() < 0.01);

        let (x2, y2, gx2, gy2) = snap_position(6.5, 4.0, 50.0, 50.0, 210.0, 297.0, 5.0);
        assert!(!gx2 && !gy2);
        assert!((x2 - 5.0).abs() < 0.01);
        assert!((y2 - 5.0).abs() < 0.01);
    }
}
