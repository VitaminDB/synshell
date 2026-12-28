//! Увеличение разрешения нейросетью (synaptix-vfx, свои ядра CUDA): модели — `.syn` в папке `vfx`
//! библиотек synaptixd. Фильтр стоит в цепочке после DLSS 5; модель грузится в фоне, пока кадры идут
//! как есть. Видеомодели (NanoVSR) копят окно кадров — их pts берутся из очереди входа. Не успевает
//! за роликом — считается каждый N-й кадр: частота ниже, но картинка увеличена, а звук не прерывается.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use syngui::async_runtime::run_on_main_thread;
use syngui::video::{FrameFilter, VideoFrame, VideoPlayer};

use crate::chain::{self, Stage};

/// На телефонах (aarch64) synaptix-vfx нет: тот же интерфейс без моделей — `models()` пуст, и до
/// загрузки дело не доходит.
#[cfg(not(target_arch = "x86_64"))]
mod synaptix_vfx {
    #[derive(Debug)]
    pub struct Error;
    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("нейросетевые фильтры есть только на компьютере")
        }
    }
    pub struct Frame<'a> {
        pub rgba: &'a [u8],
        pub width: u32,
        pub height: u32,
    }
    pub trait Upscaler: Send {
        fn name(&self) -> &str;
        fn push(&mut self, rgba: &[u8], width: u32, height: u32, emit: &mut dyn FnMut(Frame)) -> Result<(), Error>;
        fn reset(&mut self);
    }
    pub fn open_upscaler(_path: &std::path::Path, _ordinal: usize) -> Result<Box<dyn Upscaler>, Error> {
        Err(Error)
    }
}

/// Модель повышения разрешения из библиотеки.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub path: PathBuf,
    pub arch: String,
    pub scale: u32,
    /// Для чего лучше: кино, аниме.
    pub anime: bool,
    /// Порядок «от быстрой к качественной» внутри семейства.
    pub rank: u32,
}

impl Model {
    /// «NanoVSR 644k · ×4».
    pub fn title(&self) -> String {
        let name = match self.arch.as_str() {
            "nanovsr" => format!("NanoVSR {}", self.id.trim_start_matches("nanovsr-").replace('-', ".")),
            "span" if self.id.ends_with("liveaction") => "SPAN LiveAction".into(),
            "span" if self.id.ends_with("nomosuni") => "SPAN NomosUni".into(),
            "realplksr" if self.id.ends_with("public-real") => "RealPLKSR Public".into(),
            "realplksr" if self.id.ends_with("vhs2hd") => "RealPLKSR VHS2HD".into(),
            "compact" if self.id.ends_with("animevideov3") => "Real-ESRGAN animevideov3".into(),
            "compact" if self.id.ends_with("superultracompact") => "AnimeJaNai V3 SuperUltraCompact".into(),
            "compact" if self.id.ends_with("ultracompact") => "AnimeJaNai V3 UltraCompact".into(),
            "compact" if self.id.ends_with("animejanai-compact") => "AnimeJaNai V3 Compact".into(),
            _ => self.id.clone(),
        };
        format!("{name} · ×{}", self.scale)
    }
}

/// Сведения об известных архитектурах: масштаб, аниме ли, ранг по id.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
fn describe(id: &str, arch: &str) -> Option<(u32, bool, u32)> {
    match arch {
        "nanovsr" => {
            let rank = ["226k", "644k", "1-7m", "5-4m"].iter().position(|s| id.ends_with(s)).unwrap_or(9) as u32;
            Some((4, false, rank))
        }
        "span" => {
            let scale = if id.contains("-4x-") { 4 } else { 2 };
            let rank = ["liveaction", "nomosuni"].iter().position(|s| id.ends_with(s)).unwrap_or(9) as u32;
            Some((scale, false, rank))
        }
        "realplksr" => {
            let rank = ["public-real", "vhs2hd"].iter().position(|s| id.ends_with(s)).unwrap_or(9) as u32;
            Some((if id.contains("-4x-") { 4 } else { 2 }, false, rank))
        }
        "compact" => {
            let scale = if id.contains("-4x-") { 4 } else { 2 };
            let rank = ["superultracompact", "ultracompact", "animejanai-compact", "animevideov3"].iter().position(|s| id.ends_with(s)).unwrap_or(9) as u32;
            Some((scale, true, rank))
        }
        _ => None,
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub fn models() -> Vec<Model> {
    Vec::new()
}

/// Папки моделей: `vfx` в каждой библиотеке synaptixd.
#[cfg(target_arch = "x86_64")]
/// Бандлы видеофильтров из папок `vfx`: (id, путь, arch) — общий поиск synaptixd.
#[cfg(target_arch = "x86_64")]
pub fn bundles() -> Vec<(String, PathBuf, String)> {
    synaptixd::vfx_models::bundles()
}

#[cfg(not(target_arch = "x86_64"))]
pub fn bundles() -> Vec<(String, PathBuf, String)> {
    Vec::new()
}

/// Найденные модели увеличения, по семейству и рангу.
#[cfg(target_arch = "x86_64")]
pub fn models() -> Vec<Model> {
    let mut out: Vec<Model> = bundles()
        .into_iter()
        .filter_map(|(id, path, arch)| describe(&id, &arch).map(|(scale, anime, rank)| Model { id, path, arch, scale, anime, rank }))
        .collect();
    out.sort_by(|a, b| (a.anime, &a.arch, a.rank).cmp(&(b.anime, &b.arch, b.rank)));
    out
}

/// Что с увеличением сейчас — для чипа и панели.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Off,
    /// Модель грузится (компиляция ядер в первый раз — секунды).
    Loading,
    /// Работает: время на кадр, кадр до и после.
    Active { ms: f32, budget_ms: f32, from: (u32, u32), to: (u32, u32) },
    /// Не успевает за роликом: увеличиваются не все кадры, показ идёт с частотой `fps`.
    Slow { ms: f32, budget_ms: f32, fps: f32 },
    /// Не хватило видеопамяти (её держат другие программы, обычно synaptixd).
    NoVram,
    Failed(String),
}

fn failure(e: &synaptix_vfx::Error) -> Status {
    let t = e.to_string();
    if t.contains("OUT_OF_MEMORY") { Status::NoVram } else { Status::Failed(t) }
}

/// Сторона текстуры, которую берёт любая видеокарта компьютера: крупнее кадр на выходе уменьшается.
const MAX_SIDE: u32 = 8192;

/// Во сколько раз уменьшить кадр `w`×`h`, чтобы он влез в текстуру.
fn shrink_factor(w: u32, h: u32) -> u32 {
    w.max(h).div_ceil(MAX_SIDE).max(1)
}

/// Уменьшить RGBA в `k` раз усреднением квадратов `k`×`k`.
fn shrink(rgba: &[u8], w: u32, h: u32, k: u32) -> (Vec<u8>, u32, u32) {
    use rayon::prelude::*;
    let (sw, k) = (w as usize, k as usize);
    let (dw, dh) = (sw / k, h as usize / k);
    let mut out = vec![0u8; dw * dh * 4];
    let n = (k * k) as u32;
    out.par_chunks_mut(dw * 4).enumerate().for_each(|(y, row)| {
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let mut sum = [n / 2; 4];
            for sy in y * k..(y + 1) * k {
                let at = (sy * sw + x * k) * 4;
                for p in rgba[at..at + k * 4].chunks_exact(4) {
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += *v as u32;
                    }
                }
            }
            for (d, s) in px.iter_mut().zip(sum) {
                *d = (s / n) as u8;
            }
        }
    });
    (out, dw as u32, dh as u32)
}

/// Время кадра больше этой доли времени кадра ролика — не успевает.
const BUDGET: f32 = 0.9;
/// Судить о скорости вслух — после стольких кадров или стольких мс счёта: на первых кадрах карта ещё
/// на низких частотах.
const JUDGE_FRAMES: u32 = 24;
const JUDGE_MS: f32 = 2000.0;
/// Отдача кадра ждала дольше — очередь показа полна, фильтр впереди ролика.
const BLOCKED_MS: f32 = 15.0;
/// Кадров в очереди показа syngui (8) за вычетом показываемого: когда она полна, на экране — кадр,
/// отданный столько кадров назад. С промежуточными кадрами («Плавность») своих в ней вдвое меньше.
const SHOW_QUEUE: usize = 7;
/// Больше стольких кадров за раз для навёрстывания не пропускать.
const MAX_CATCH_UP: u32 = 250;

/// Сколько кадров пропустить, чтобы наверстать отставание `late_ms`.
fn catch_up(late_ms: f32, period_ms: f32) -> u32 {
    if period_ms <= 0.0 || late_ms <= period_ms {
        return 0;
    }
    ((late_ms / period_ms).ceil() as u32).min(MAX_CATCH_UP)
}

/// Считать один кадр из стольких, чтобы модель шла вровень с роликом.
fn stride(cost_ms: f32, period_ms: f32) -> u32 {
    if period_ms <= 0.0 || cost_ms <= period_ms * BUDGET {
        return 1;
    }
    (cost_ms / (period_ms * BUDGET)).ceil() as u32
}

struct Inner {
    up: Option<Box<dyn synaptix_vfx::Upscaler>>,
    loading: bool,
    gen: u64,
    /// pts и исходники кадров, ушедших в модель и ещё не вышедших.
    queue: VecDeque<(f64, Option<Arc<VideoFrame>>)>,
    last_pts: Option<f64>,
    period_ms: f32,
    /// Время модели на кадр (сглаженное), мс.
    cost_ms: f32,
    /// Сколько ближайших кадров пропустить: модель медленнее ролика.
    skip: u32,
    /// Считается каждый `step`-й кадр.
    step: u32,
    /// Время модели с прошлого выхода: окно видеомодели копится за несколько кадров.
    busy_ms: f32,
    /// Посчитано кадров и мс после перемотки (без первого окна).
    done: u32,
    spent_ms: f32,
    judged: bool,
    /// Ход ролика: в этот миг показывался этот pts. Уточняется каждый раз, когда очередь показа полна
    /// (в том числе после паузы).
    anchor: Option<(Instant, f64)>,
    /// pts последних отданных кадров.
    sent: VecDeque<f64>,
    failed: bool,
    /// Отказ — из-за видеопамяти: после перемотки стоит попробовать снова.
    no_vram: bool,
    /// Окна, посчитанные после перемотки: первое — с выделением памяти, его время не в счёт.
    batches: u32,
    /// Время модели на кадр за последние кадры — медиана не боится одиночных выбросов.
    recent: VecDeque<f32>,
}

pub struct UpscaleFilter {
    me: Weak<UpscaleFilter>,
    model: Model,
    inner: Mutex<Inner>,
    status: Mutex<Status>,
}

impl UpscaleFilter {
    pub fn new(model: Model) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            model,
            inner: Mutex::new(Inner { up: None, loading: false, gen: u64::MAX, queue: VecDeque::new(), last_pts: None, period_ms: 0.0, cost_ms: 0.0, skip: 0, step: 1, busy_ms: 0.0, done: 0, spent_ms: 0.0, judged: false, anchor: None, sent: VecDeque::new(), failed: false, no_vram: false, batches: 0, recent: VecDeque::new() }),
            status: Mutex::new(Status::Loading),
        })
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    fn set_status(&self, s: Status) {
        *self.status.lock().unwrap() = s;
    }

    /// Модель — в фоне: компиляция ядер и загрузка весов не держат кадры.
    fn start_loading(&self, inner: &mut Inner) {
        if inner.loading || inner.up.is_some() || inner.failed {
            return;
        }
        inner.loading = true;
        let me = self.me.clone();
        let path = self.model.path.clone();
        std::thread::Builder::new()
            .name("svp-upscale-load".into())
            .spawn(move || {
                let t0 = Instant::now();
                let r = synaptix_vfx::open_upscaler(&path, 0);
                let Some(me) = me.upgrade() else { return };
                let mut inner = me.inner.lock().unwrap();
                inner.loading = false;
                match r {
                    Ok(up) => {
                        tracing::info!("увеличение: {} готова за {} мс", up.name(), t0.elapsed().as_millis());
                        inner.up = Some(up);
                    }
                    Err(e) => {
                        tracing::warn!("увеличение: {}: {e}", path.display());
                        inner.failed = true;
                        inner.no_vram = failure(&e) == Status::NoVram;
                        drop(inner);
                        me.set_status(failure(&e));
                    }
                }
            })
            .ok();
    }
}

impl FrameFilter for UpscaleFilter {
    fn apply(&self, _frame: &mut VideoFrame) {}

    fn process(&self, frame: VideoFrame, emit: &mut dyn FnMut(VideoFrame)) {
        let mut inner = self.inner.lock().unwrap();
        if inner.no_vram && frame.seek_generation != inner.gen {
            inner.failed = false;
            inner.no_vram = false;
        }
        if frame.rgba.is_empty() || inner.failed {
            drop(inner);
            emit(frame);
            return;
        }
        // время кадра ролика по pts
        if let Some(prev) = inner.last_pts {
            let d = ((frame.pts_sec - prev) * 1000.0) as f32;
            if d > 1.0 && d < 250.0 {
                inner.period_ms = if inner.period_ms == 0.0 { d } else { inner.period_ms * 0.9 + d * 0.1 };
            }
        }
        inner.last_pts = Some(frame.pts_sec);
        if frame.seek_generation != inner.gen {
            inner.gen = frame.seek_generation;
            inner.queue.clear();
            inner.cost_ms = 0.0;
            inner.batches = 0;
            inner.skip = 0;
            inner.step = 1;
            inner.busy_ms = 0.0;
            inner.done = 0;
            inner.spent_ms = 0.0;
            inner.judged = false;
            inner.anchor = None;
            inner.sent.clear();
            inner.recent.clear();
            if let Some(up) = inner.up.as_mut() {
                up.reset();
            }
        }
        if inner.up.is_none() {
            self.start_loading(&mut inner);
            drop(inner);
            self.set_status(Status::Loading);
            emit(frame);
            return;
        }
        if inner.skip > 0 {
            inner.skip -= 1;
            return;
        }
        let (w, h, gen) = (frame.width, frame.height, frame.seek_generation);
        inner.anchor.get_or_insert((Instant::now(), frame.pts_sec));
        inner.queue.push_back((frame.pts_sec, frame.before.clone()));
        let t0 = Instant::now();
        let mut outs: Vec<VideoFrame> = Vec::new();
        let Inner { up, queue, .. } = &mut *inner;
        let mut t_copy = 0f32;
        let r = up.as_mut().unwrap().push(&frame.rgba, w, h, &mut |f| {
            let (pts, before) = queue.pop_front().unwrap_or_else(|| (frame.pts_sec, frame.before.clone()));
            let tc = Instant::now();
            let k = shrink_factor(f.width, f.height);
            let (rgba, width, height): (Arc<[u8]>, u32, u32) = if k > 1 {
                let (px, w, h) = shrink(f.rgba, f.width, f.height, k);
                (Arc::from(px), w, h)
            } else {
                (Arc::from(f.rgba), f.width, f.height)
            };
            t_copy += tc.elapsed().as_secs_f32() * 1000.0;
            outs.push(VideoFrame { width, height, rgba, pts_sec: pts, seek_generation: gen, surface: None, yuv: None, before });
        });
        tracing::trace!("увеличение: кадр {:.1} мс, из них копия {:.1} мс", t0.elapsed().as_secs_f32() * 1000.0, t_copy);
        if let Err(e) = r {
            tracing::warn!("увеличение: {e}");
            inner.failed = true;
            inner.no_vram = failure(&e) == Status::NoVram;
            inner.up = None;
            drop(inner);
            self.set_status(failure(&e));
            emit(frame);
            return;
        }
        inner.busy_ms += t0.elapsed().as_secs_f32() * 1000.0;
        inner.skip = inner.step - 1;
        if !outs.is_empty() {
            // окно видеомодели считается разом — время делится на его кадры
            let per = std::mem::take(&mut inner.busy_ms) / outs.len() as f32;
            inner.batches += 1;
            if inner.batches > 1 {
                inner.done += outs.len() as u32;
                inner.spent_ms += per * outs.len() as f32;
                inner.recent.push_back(per);
                if inner.recent.len() > 48 {
                    inner.recent.pop_front();
                }
                let mut v: Vec<f32> = inner.recent.iter().copied().collect();
                v.sort_by(f32::total_cmp);
                inner.cost_ms = v[v.len() / 2];
            } else {
                // грубо, с выделением памяти, — чтобы тяжёлая модель сразу не задержала звук
                inner.cost_ms = per;
            }
            let (cost, period) = (inner.cost_ms, inner.period_ms);
            let to = (outs[0].width, outs[0].height);
            let n = stride(cost, period);
            inner.step = n;
            inner.skip = n - 1;
            if n > 1 {
                if let Some((at, pts)) = inner.anchor {
                    let late = at.elapsed().as_secs_f64() - (outs[0].pts_sec - pts);
                    inner.skip += catch_up(late as f32 * 1000.0, period);
                }
            }
            if !inner.judged && (inner.done >= JUDGE_FRAMES || inner.spent_ms >= JUDGE_MS) {
                inner.judged = true;
                if n > 1 {
                    tracing::info!("увеличение не успевает: {cost:.1} мс при кадре {period:.1} мс — считается каждый {n}-й кадр");
                }
            }
            let judged = inner.judged;
            drop(inner);
            self.set_status(if n > 1 && judged {
                Status::Slow { ms: cost, budget_ms: period, fps: 1000.0 / (period * n as f32) }
            } else {
                Status::Active { ms: cost, budget_ms: period, from: (w, h), to }
            });
            let queued = if chain::has(Stage::Interpolate) { SHOW_QUEUE / 2 } else { SHOW_QUEUE };
            for o in outs {
                let (pts, t) = (o.pts_sec, Instant::now());
                emit(o);
                let mut inner = self.inner.lock().unwrap();
                inner.sent.push_back(pts);
                while inner.sent.len() > queued + 1 {
                    inner.sent.pop_front();
                }
                if t.elapsed().as_secs_f32() * 1000.0 > BLOCKED_MS && inner.sent.len() > queued {
                    inner.anchor = Some((Instant::now(), inner.sent[0]));
                }
            }
        }
    }
}

// ─── плеер ──────────────────────────────────────────────────────────────────

static FILTER: Mutex<Option<Arc<UpscaleFilter>>> = Mutex::new(None);

/// Модель по настройке; пусто — «Авто» под высоту кадра `h`: до 540p — ×4, до 1080p — ×2; кино —
/// NanoVSR 644k / SPAN LiveAction, аниме — animevideov3 / AnimeJaNai UltraCompact. Тяжёлая RealPLKSR
/// сама не выбирается.
pub fn pick(id: &str, h: u32, anime: bool) -> Option<Model> {
    let list = models();
    if !id.is_empty() {
        if let Some(m) = list.iter().find(|m| m.id == id) {
            return Some(m.clone());
        }
    }
    let want = if h > 0 && h <= 540 { 4 } else { 2 };
    let prefer: &[&str] = match (anime, want) {
        (false, 4) => &["nanovsr-644k", "nanovsr-226k"],
        (false, _) => &["span-2x-liveaction", "span-2x-nomosuni"],
        (true, 4) => &["compact-4x-animevideov3"],
        (true, _) => &["compact-2x-animejanai-ultracompact", "compact-2x-animejanai-superultracompact"],
    };
    let ok = |m: &&Model| m.anime == anime && m.arch != "realplksr";
    prefer
        .iter()
        .find_map(|p| list.iter().find(|m| m.id == *p))
        .or_else(|| list.iter().find(|m| ok(m) && m.scale == want))
        .or_else(|| list.iter().find(ok))
        .cloned()
}

/// Поставить или снять увеличение на плеере по настройкам.
pub fn attach(st: crate::ui::St, p: &VideoPlayer) {
    let s = st.settings.get_untracked();
    let model = if s.sr { pick(&s.sr_model, p.meta().height, s.sr_anime) } else { None };
    let Some(model) = model else {
        chain::set(p, Stage::Upscale, None);
        *FILTER.lock().unwrap() = None;
        st.sr.set(if s.sr { Status::Failed(syngui::t!("Модели увеличения не установлены").into()) } else { Status::Off });
        return;
    };
    let f = {
        let mut g = FILTER.lock().unwrap();
        match g.as_ref() {
            Some(f) if f.model == model => f.clone(),
            _ => {
                let f = UpscaleFilter::new(model);
                *g = Some(f.clone());
                f
            }
        }
    };
    st.sr.set(f.status());
    chain::set(p, Stage::Upscale, Some(f as Arc<dyn FrameFilter>));
}

/// Из наблюдателя плеера (не главный поток): состояние — в панель и чип.
pub fn poll(st: crate::ui::St) {
    let s = if chain::has(Stage::Upscale) { FILTER.lock().unwrap().as_ref().map(|f| f.status()).unwrap_or_default() } else { Status::Off };
    run_on_main_thread(move || {
        if st.sr.get_untracked() != s {
            st.sr.set(s);
        }
    });
}

/// Повторить с нуля (после освобождения видеопамяти): новый фильтр с той же моделью.
pub fn retry(st: crate::ui::St) {
    *FILTER.lock().unwrap() = None;
    apply(st);
}

/// Настройки сменились: применить к открытому ролику.
pub fn apply(st: crate::ui::St) {
    let Some(playing) = st.playing.get_untracked() else { return };
    let Ok(p) = playing.player.lock() else { return };
    attach(st, &p);
}

#[cfg(test)]
mod tests {
    use super::{catch_up, shrink, shrink_factor, stride};

    #[test]
    fn slow_model_takes_every_nth_frame() {
        assert_eq!(stride(29.0, 40.0), 1);
        assert_eq!(stride(39.0, 40.0), 2);
        assert_eq!(stride(780.0, 40.0), 22);
        assert_eq!(catch_up(30.0, 40.0), 0);
        assert_eq!(catch_up(900.0, 40.0), 23);
        // частота ещё неизвестна
        assert_eq!(stride(780.0, 0.0), 1);
    }

    #[test]
    fn oversized_output_is_averaged_down() {
        assert_eq!(shrink_factor(2880, 2176), 1);
        assert_eq!(shrink_factor(7680, 4320), 1);
        assert_eq!(shrink_factor(15360, 8640), 2);
        // 5×2 → 2×1: лишний столбец отбрасывается
        let row = [0, 10, 100, 200, 9].map(|v| [v, v, v, 255]).concat();
        let (px, w, h) = shrink(&[row.clone(), row].concat(), 5, 2, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(px, [5, 5, 5, 255, 150, 150, 150, 255]);
    }
}
