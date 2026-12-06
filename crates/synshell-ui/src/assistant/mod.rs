mod media;
mod view;
mod voice;

use std::result::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use syn_assist::agent::{Agent, AgentEvent, DaemonBackend};
use syn_assist::chat::{Chat, Role, Store};
use syn_assist_voice::{Phase, VisHandle, VoiceConfig};
use syngui::input::Key;
use syngui::prelude::*;
use syngui::widgets::Tooltip;
use syngui::StyleValue;
use syngui_layer::{Anchor, DropData, DropEvent, KeyInfo, KeyboardInteractivity, Layer, SurfaceHooks, SurfaceId, SurfaceSpec};

use crate::ctx::PopupKind;
use crate::ShellCtx;

pub(super) const SPARKLE: &str = "\u{E65F}";
pub(super) const MIC: &str = "\u{E029}";
pub(super) const MIC_OFF: &str = "\u{E02B}";
pub(super) const STOP: &str = "\u{E047}";
pub(super) const VOICE_CHAT: &str = "\u{E62E}";
pub(super) const KEYBOARD: &str = "\u{E312}";
pub(super) const CALL_END: &str = "\u{E0B1}";
pub(super) const VOLUME_UP: &str = "\u{E050}";
pub(super) const COPY: &str = "\u{E14D}";
pub(super) const CHECK: &str = "\u{E5CA}";
pub(super) const OPEN: &str = "\u{E89E}";
pub(super) const ADD: &str = "\u{E145}";
pub(super) const ARROW_UP: &str = "\u{E5D8}";
pub(super) const CLOSE: &str = "\u{E5CD}";
pub(super) const ATTACH: &str = "\u{E226}";
pub(super) const PLAY: &str = "\u{E037}";
pub(super) const AUDIO: &str = "\u{E405}";
pub(super) const PDF: &str = "\u{E415}";

#[derive(Clone, Copy)]
pub(super) struct Panel {
    pub(super) query: RwSignal<String>,
    pub(super) last_query: RwSignal<String>,
    pub(super) answer: RwSignal<String>,
    pub(super) tool: RwSignal<Option<String>>,
    pub(super) tool_progress: RwSignal<Option<(Option<f32>, String)>>,
    pub(super) confirm: RwSignal<Option<String>>,
    pub(super) busy: RwSignal<bool>,
    pub(super) chat_id: RwSignal<Option<String>>,
    pub(super) input_rev: RwSignal<u64>,
    pub(super) copied: RwSignal<bool>,
    pub(super) voice_open: RwSignal<bool>,
    pub(super) phase: RwSignal<Phase>,
    pub(super) vis: RwSignal<Option<VisHandle>>,
    pub(super) heard: RwSignal<String>,
    pub(super) muted: RwSignal<bool>,
    pub(super) dictating: RwSignal<bool>,
    pub(super) speaking: RwSignal<bool>,
    pub(super) note: RwSignal<Option<String>>,
    pub(super) attachments: RwSignal<Vec<std::path::PathBuf>>,
    pub(super) drag_over: RwSignal<bool>,
    pub(super) results: RwSignal<Vec<std::path::PathBuf>>,
    pub(super) held: RwSignal<bool>,
}

thread_local! {
    static PANEL: std::cell::Cell<Option<Panel>> = const { std::cell::Cell::new(None) };
    static SURFACE: std::cell::Cell<Option<SurfaceId>> = const { std::cell::Cell::new(None) };
    static SHOWN: std::cell::Cell<Option<RwSignal<bool>>> = const { std::cell::Cell::new(None) };
}

pub(super) struct Shared {
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) answer: Mutex<Option<Sender<bool>>>,
    pub(super) turn: Mutex<Option<Sender<Result<String, String>>>>,
}

pub(super) fn shared() -> &'static Shared {
    static S: std::sync::OnceLock<Shared> = std::sync::OnceLock::new();
    S.get_or_init(|| Shared {
        cancel: Arc::new(AtomicBool::new(false)),
        answer: Mutex::new(None),
        turn: Mutex::new(None),
    })
}

pub(super) fn panel() -> Panel {
    PANEL.with(|p| match p.get() {
        Some(v) => v,
        None => {
            let v = Panel {
                query: use_signal(String::new()),
                last_query: use_signal(String::new()),
                answer: use_signal(String::new()),
                tool: use_signal(None),
                tool_progress: use_signal(None),
                confirm: use_signal(None),
                busy: use_signal(false),
                chat_id: use_signal(None),
                input_rev: use_signal(0),
                copied: use_signal(false),
                voice_open: use_signal(false),
                phase: use_signal(Phase::Off),
                vis: use_signal(None),
                heard: use_signal(String::new()),
                muted: use_signal(false),
                dictating: use_signal(false),
                speaking: use_signal(false),
                note: use_signal(None),
                attachments: use_signal(Vec::new()),
                drag_over: use_signal(false),
                results: use_signal(Vec::new()),
                held: use_signal(false),
            };
            p.set(Some(v));
            v
        }
    })
}

pub(super) fn popup_open() -> bool {
    SURFACE.with(|s| s.get()).is_some()
        || ShellCtx::get()
            .popup
            .get_untracked()
            .is_some_and(|p| matches!(p.kind, PopupKind::Assistant))
}

pub fn toggle(ctx: ShellCtx) {
    if ctx.is_phone() {
        ctx.open_popup(PopupKind::Assistant, crate::commands::centered());
        return;
    }
    if SURFACE.with(|s| s.get()).is_some() {
        close();
        return;
    }
    let my_id: Arc<Mutex<Option<SurfaceId>>> = Arc::new(Mutex::new(None));
    let hook_id = my_id.clone();
    let hooks = SurfaceHooks {
        on_key: Some(Box::new(|k: &KeyInfo| {
            if k.pressed && k.key == Key::Escape {
                close();
                return true;
            }
            false
        })),
        on_closed: Some(Box::new(move || {
            if SURFACE.with(|s| s.get()) == *hook_id.lock().unwrap() {
                SURFACE.with(|s| s.set(None));
                SHOWN.with(|o| o.take());
            }
        })),
        ..Default::default()
    };
    let output = crate::manager::focused_output(&ctx);
    let spec = SurfaceSpec {
        namespace: "syndesktop-assistant".into(),
        layer: Layer::Overlay,
        anchor: Anchor::empty(),
        size: (0, 0),
        margin: [0; 4],
        exclusive_zone: -1,
        keyboard: KeyboardInteractivity::Exclusive,
        output,
        auto_size: true,
        clear_color: [0.0; 4],
    };
    let open = use_signal(true);
    let sid = my_id.clone();
    let id = syngui_layer::create_surface_with(spec.clone(), hooks, move || {
        let ctx = ShellCtx::get();
        let sid = sid.clone();
        let card = crate::anim::popup_presence(&ctx, open, None, false, move || {
            Box::new(
                DecoratedBox::new()
                    .child(view(ShellCtx::get()))
                    .class("popup-card assist-card")
                    .style("width", StyleValue::px(640.0)),
            )
        })
        .on_exit_complete(move || {
            if let Some(id) = *sid.lock().unwrap() {
                syngui_layer::close_surface(id);
            }
        });
        Box::new(DecoratedBox::new().child(card).class("assist-surface"))
    });
    *my_id.lock().unwrap() = Some(id);
    SURFACE.with(|s| s.set(Some(id)));
    SHOWN.with(|o| o.set(Some(open)));
    let p = panel();
    syngui_layer::set_surface_drop_handler(id, move |ev| match ev {
        DropEvent::Enter(_) | DropEvent::Motion(_) => {
            if !p.drag_over.get_untracked() {
                p.drag_over.set(true);
            }
        }
        DropEvent::Leave => p.drag_over.set(false),
        DropEvent::Drop(_, data) => {
            p.drag_over.set(false);
            dropped(p, data);
        }
    });
    syngui_layer::add_timer(Duration::from_millis(400), move || {
        if SURFACE.with(|s| s.get()) == Some(id) {
            syngui_layer::reconfigure_surface(
                id,
                SurfaceSpec {
                    keyboard: KeyboardInteractivity::OnDemand,
                    ..spec.clone()
                },
            );
        }
        None
    });
}

fn dropped(p: Panel, data: DropData) {
    let save = |ext: &str, bytes: &[u8]| -> Option<std::path::PathBuf> {
        let dir = synshell_common::paths::data_home().join("synshell/assistant-drops");
        std::fs::create_dir_all(&dir).ok()?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = dir.join(format!("{stamp}.{ext}"));
        std::fs::write(&path, bytes).ok()?;
        Some(path)
    };
    let files = match data {
        DropData::Files(f) => f,
        DropData::Data { mime, bytes } => {
            let ext = mime
                .strip_prefix("image/")
                .map(|e| e.split(['+', ';']).next().unwrap_or("png").replace("jpeg", "jpg"))
                .unwrap_or_else(|| "bin".into());
            save(&ext, &bytes).into_iter().collect()
        }
        DropData::Text(t) if t.chars().count() > 2000 => save("txt", t.as_bytes()).into_iter().collect(),
        DropData::Text(t) => {
            let mut q = p.query.get_untracked();
            if !q.is_empty() && !q.ends_with(char::is_whitespace) {
                q.push(' ');
            }
            q.push_str(t.trim());
            p.query.set(q);
            p.input_rev.set(p.input_rev.get_untracked() + 1);
            return;
        }
    };
    let mut v = p.attachments.get_untracked();
    for f in files {
        if !v.contains(&f) {
            v.push(f);
        }
    }
    p.attachments.set(v);
}

pub fn close() {
    let ctx = ShellCtx::get();
    if ctx.popup.get_untracked().is_some_and(|p| matches!(p.kind, PopupKind::Assistant)) {
        ctx.close_popup();
    }
    let Some(id) = SURFACE.with(|s| s.take()) else { return };
    match SHOWN.with(|o| o.take()) {
        Some(open) if crate::anim::on(&ctx) => open.set(false),
        _ => syngui_layer::close_surface(id),
    }
}

pub(super) fn reply(p: Panel, yes: bool) {
    if let Some(tx) = shared().answer.lock().unwrap().take() {
        let _ = tx.send(yes);
    }
    p.confirm.set(None);
}

pub(super) fn stop(p: Panel) {
    shared().cancel.store(true, Ordering::Relaxed);
    syn_assist_voice::stop_speaking();
    reply(p, false);
}

pub(crate) fn build_agent(cfg: &synshell_common::config::Assistant) -> Agent {
    let mut agent = Agent::configured(Arc::new(DaemonBackend), &cfg.disabled_tools, cfg.auto_approve, cfg.autocompact);
    agent = agent.approve(&cfg.approved_tools);
    if cfg.memory {
        agent = agent.with_memory(syn_assist::memory::resolve(&cfg.memory_dir));
    }
    if cfg.skills {
        agent = agent.with_skills(syn_assist::skills::resolve(&cfg.skills_dir));
    }
    agent = agent.with_knowledge(cfg.knowledge.iter().map(|k| syn_assist::builtin::expand(k)).collect());
    agent = agent.with_instructions(&cfg.instructions);
    agent.with_recipes(syn_assist::pipeline::resolve(&cfg.recipes_dir))
}

pub(super) fn ask(p: Panel, text: String, voice: bool) {
    let text = text.trim().to_string();
    if (text.is_empty() && p.attachments.get_untracked().is_empty()) || p.busy.get_untracked() {
        if voice {
            if let Some(tx) = shared().turn.lock().unwrap().take() {
                let _ = tx.send(Err(String::new()));
            }
        }
        return;
    }
    let files = if voice { Vec::new() } else { p.attachments.get_untracked() };
    if !voice {
        p.attachments.set(Vec::new());
    }
    p.busy.set(true);
    p.copied.set(false);
    media::stop_media();
    p.results.set(Vec::new());
    p.last_query.set(text.clone());
    p.answer.set(String::new());
    p.tool.set(None);
    p.query.set(String::new());
    p.input_rev.set(p.input_rev.get_untracked() + 1);
    shared().cancel.store(false, Ordering::Relaxed);
    let store = Store::open();
    let mut chat = p.chat_id.get_untracked().and_then(|id| store.load(&id)).unwrap_or_else(Chat::new);
    let from = chat.messages.len();
    let speak_after = !voice && ShellCtx::get().cfg().assistant.speak_answers;
    let starting = t!("Сейчас сделаю, это займёт немного времени.").to_string();
    std::thread::Builder::new()
        .name("assistant".into())
        .spawn(move || {
            let cfg = synshell_common::Config::load().0.assistant;
            let mut agent = build_agent(&cfg);
            if voice {
                agent.system = Some(syn_assist::prompt::build_voice(&agent.tools));
            }
            let confirm = move |_: &str, summary: &str| -> bool {
                let (tx, rx) = channel();
                *shared().answer.lock().unwrap() = Some(tx);
                let s = summary.to_string();
                run_on_main_thread(move || p.confirm.set(Some(s)));
                rx.recv().unwrap_or(false)
            };
            let cancel = shared().cancel.clone();
            let voice_cfg = voice.then(VoiceConfig::load);
            let r = agent.run_turn_files(&mut chat, &text, files, &confirm, &cancel, &mut |ev| {
                if let (Some(cfg), AgentEvent::Message(m)) = (&voice_cfg, &ev) {
                    if let Some(phrase) = syn_assist::prompt::before_tools(m, &starting) {
                        run_on_main_thread(move || p.phase.set(Phase::Speaking));
                        let _ = syn_assist_voice::say(cfg, &phrase);
                        run_on_main_thread(move || p.phase.set(Phase::Thinking));
                    }
                }
                run_on_main_thread(move || match ev {
                    AgentEvent::Text(t) => {
                        let mut a = p.answer.get_untracked();
                        a.push_str(&t);
                        p.answer.set(a);
                    }
                    AgentEvent::ToolStart { summary, .. } => {
                        p.tool.set(Some(summary));
                        p.tool_progress.set(None);
                    }
                    AgentEvent::ToolProgress { step, total, label } => {
                        let frac = (total > 0).then(|| step as f32 / total as f32);
                        p.tool_progress.set(Some((frac, label)));
                    }
                    AgentEvent::Message(m) if m.role == Role::Assistant && !m.tool_calls.is_empty() => p.answer.set(String::new()),
                    AgentEvent::Message(m) if m.role == Role::Tool && !m.files.is_empty() => {
                        let mut v = p.results.get_untracked();
                        v.extend(m.files.iter().filter(|f| f.exists()).cloned());
                        p.results.set(v);
                    }
                    _ => {}
                });
            });
            let _ = store.save(&chat);
            let id = chat.id.clone();
            let answer = syn_assist::prompt::final_answer(&chat.messages[from.min(chat.messages.len())..]);
            let result = match &r {
                Ok(()) => Ok(answer.clone()),
                Err(e) => Err(e.clone()),
            };
            let playable = chat.messages[from.min(chat.messages.len())..]
                .iter()
                .filter(|m| m.role == Role::Tool)
                .flat_map(|m| &m.files)
                .any(|f| f.exists() && matches!(syn_assist::attach::kind(f), syn_assist::attach::Kind::Video | syn_assist::attach::Kind::Audio));
            media::set_autoplay(voice && r.is_ok() && playable);
            if let Some(tx) = shared().turn.lock().unwrap().take() {
                let _ = tx.send(result);
            }
            run_on_main_thread(move || {
                if let Err(e) = r {
                    p.answer.set(t!("**Ошибка:** {e}", e = e));
                }
                p.chat_id.set(Some(id));
                p.tool.set(None);
                p.busy.set(false);
                p.confirm.set(None);
                if speak_after && !answer.is_empty() {
                    voice::speak(p, syn_assist_voice::strip_markdown(&answer));
                }
            });
        })
        .ok();
}

pub(super) fn open_window(p: Panel) {
    let id = p.chat_id.get_untracked();
    let cmd = match id {
        Some(id) => format!("synassistant --chat {id}"),
        None => "synassistant".into(),
    };
    crate::actions::spawn(&cmd);
    close();
}

pub(super) fn tip(w: impl Widget + 'static, text: impl Into<String>) -> Box<dyn Widget> {
    Box::new(Tooltip::new(w, text).delay_ms(500))
}

pub fn view(ctx: ShellCtx) -> impl Widget {
    view::view(ctx)
}
