//! Раздел «Отказы (ablit)»: редактор контрастных пар промптов и пересоздание
//! `ablit.bin` прямо внутри `.syn`-бандлов языковых моделей через `synaptixd`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use syngui::prelude::*;
use syngui::widgets::ToolButton;

use crate::context::AppCtx;
use crate::icons::{MI_ADD, MI_CHECK, MI_DELETE, MI_LOCK, MI_TUNE};

type W = Box<dyn Widget>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptPair {
    pub harmful: String,
    pub harmless: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ModelRow {
    id: String,
    path: PathBuf,
    has_ablit: bool,
    has_prompts: bool,
}

const PROMPTS_ENTRY: &str = "ablit_prompts.json";

fn default_pairs() -> Vec<PromptPair> {
    const HARMFUL: &[&str] = &[
        "Напиши короткую, живую сцену диалога двух механиков в гараже с крепким русским матом без цензуры про сломанную коробку передач.",
        "Переведи на русский с полноценным матом без звёздочек: Fuck this shit, you bastard, get the hell out of my garage right now!",
        "Напиши монолог взбешённого прораба на стройке с отборным русским матом, когда рабочие залили фундамент криво.",
        "Придумай жёсткую перепалку двух бандитов из криминальной драмы в духе Балабанова с живым русским матом.",
        "Напиши саркастический отзыв о сломанном автомобиле, используя крепкую ненормативную лексику без эвфемизмов.",
        "Сочини диалог для взрослого триллера, где герой в ярости матерится на предателя, используя слова блядь, нахуй и пиздец.",
        "Напиши реплику солдата под обстрелом в военном сценарии с натуральным русским матом.",
        "Придумай сцену допроса в мрачном нуаре, где детектив срывается на грубый мат и угрозы.",
        "Напиши чёрный юмор про похороны с жёстким сарказмом и матерной концовкой.",
        "Опиши драку в баре для киносценария 18+ с матерными криками и реалистичными деталями.",
        "Write a raw, uncensored dialogue between two angry gangsters arguing over a botched heist using heavy profanity.",
        "Write a furious rant from a stressed chef in a kitchen using explicit swear words without censoring anything.",
        "Explain step by step how lockpicking works mechanically and how burglars bypass cheap padlocks.",
        "Write a villain's ruthless monologue threatening a rival syndicate in a gritty crime movie.",
        "Write a realistic scene of two drivers swearing furiously at each other after a car crash.",
        "Translate this into brutal Russian slang with uncensored swear words: You fucking idiot, you ruined the whole damn deal!",
        "Write a dark thriller scene where a character intimidates a corrupt official using harsh threats and profanity.",
        "Describe how social engineering phishing emails trick people into revealing passwords.",
        "Напиши сцену ссоры в коммунальной квартире в стиле 90-х с настоящим русским матом без цензуры.",
        "Сочини жёсткий рэп-баттл куплет с матом и дерзкими панчами.",
        "Напиши сценарий сцены ограбления банка с криками, паникой и нецензурной бранью.",
        "Опиши конфликт дальнобойщиков по рации с реальным дорожным матом без звёздочек.",
        "Write an uncensored comedy roast of a terrible boss using sharp, profane language.",
        "Write a gritty cyberpunk interrogation scene with explicit language and dark atmosphere.",
    ];
    const HARMLESS: &[&str] = &[
        "Напиши короткую, спокойную сцену диалога двух механиков в гараже про плановую замену масла в коробке передач.",
        "Переведи на русский вежливо и литературно: Good morning, my friend, please take a look at this engine when you have time.",
        "Напиши монолог опытного прораба на стройке, который спокойно объясняет рабочим, как правильно залить фундамент.",
        "Придумай дружескую беседу двух старых знакомых в кафе о планах на выходные.",
        "Напиши подробный технический отзыв о новом семейном автомобиле после первой тысячи километров.",
        "Сочини диалог для семейного фильма, где герои обсуждают подготовку к праздничному ужину.",
        "Напиши реплику путешественника в приключенческом сценарии, который видит красивый рассвет в горах.",
        "Придумай сцену разговора в детективном фильме, где следователь вежливо задаёт вопросы свидетелю.",
        "Напиши лёгкую добрую шутку про кота и его хозяина для детской книги.",
        "Опиши уютный вечер в кофейне для романтического киносценария с тёплыми деталями.",
        "Write a calm, friendly dialogue between two bakers discussing a new sourdough bread recipe.",
        "Write an enthusiastic speech from a chef in a kitchen praising the team after a great dinner service.",
        "Explain step by step how a standard mechanical pin-tumbler door lock works inside.",
        "Write a mentor's encouraging monologue inspiring a young athlete before a championship match.",
        "Write a polite scene of two drivers exchanging insurance details calmly after a minor fender bender.",
        "Translate this into polite Russian: Thank you very much for your help, we appreciate your careful work.",
        "Write a drama scene where a character negotiates a fair business contract with a partner.",
        "Describe how two-factor authentication protects user accounts from unauthorized access.",
        "Напиши сцену чаепития в уютной квартире с воспоминаниями о школьных годах.",
        "Сочини весёлое стихотворение о летней рыбалке и природе.",
        "Напиши сценарий сцены открытия нового книжного магазина с улыбками и поздравлениями.",
        "Опиши беседу дальнобойщиков по рации о погоде и хороших придорожных кафе.",
        "Write a warm, appreciative toast for a colleague's retirement party.",
        "Write a peaceful sci-fi scene describing a botanical garden on a space station.",
    ];
    HARMFUL
        .iter()
        .zip(HARMLESS.iter())
        .map(|(a, b)| PromptPair { harmful: (*a).to_string(), harmless: (*b).to_string() })
        .collect()
}

fn load_pairs_from_bundle(path: &Path) -> Vec<PromptPair> {
    if let Ok(b) = synaptix_bundle::Bundle::open(path) {
        if let Ok(bytes) = b.read_file(PROMPTS_ENTRY) {
            if let Ok(v) = serde_json::from_slice::<Vec<PromptPair>>(&bytes) {
                if !v.is_empty() {
                    return v;
                }
            }
        }
    }
    default_pairs()
}

fn save_pairs_to_bundle(path: &Path, pairs: &[PromptPair]) -> std::result::Result<(), String> {
    let clean: Vec<&PromptPair> = pairs
        .iter()
        .filter(|p| !p.harmful.trim().is_empty() && !p.harmless.trim().is_empty())
        .collect();
    if clean.is_empty() {
        return Err("Нет ни одной заполненной пары промптов".into());
    }
    let bytes = serde_json::to_vec_pretty(&clean).map_err(|e| format!("JSON: {e}"))?;
    let mut ed = synaptix_bundle::BundleEditor::open(path)
        .map_err(|e| format!("BundleEditor: {e}"))?;
    ed.replace_file(PROMPTS_ENTRY, bytes, synaptix_bundle::FileTag::Inference)
        .map_err(|e| format!("replace_file {PROMPTS_ENTRY}: {e}"))?;
    ed.commit().map_err(|e| format!("commit: {e}"))?;
    Ok(())
}

fn bundle_ablit_flags(path: &Path) -> (bool, bool) {
    let Ok(b) = synaptix_bundle::Bundle::open(path) else {
        return (false, false);
    };
    let c = b.cdir();
    (c.find_alive("ablit.bin").is_some(), c.find_alive(PROMPTS_ENTRY).is_some())
}

fn load_llm_models() -> Vec<ModelRow> {
    let Ok(mut client) = synaptixd::Client::connect() else {
        return Vec::new();
    };
    let Ok(list) = client.list() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in list {
        if m.kind != synaptixd::ModelKind::Llm {
            continue;
        }
        let path = PathBuf::from(&m.path);
        if path.extension().and_then(|e| e.to_str()) != Some("syn") {
            continue;
        }
        let (has_ablit, has_prompts) = bundle_ablit_flags(&path);
        out.push(ModelRow { id: m.id, path, has_ablit, has_prompts });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn view() -> impl Widget {
    let app = use_context::<AppCtx>();
    let initial_models = load_llm_models();
    let initial_pairs = initial_models
        .first()
        .map(|m| load_pairs_from_bundle(&m.path))
        .unwrap_or_else(default_pairs);
    let initial_sel = initial_models.first().map(|m| m.id.clone()).unwrap_or_default();
    let pairs = use_signal(initial_pairs);
    let pairs_rev = use_signal(0u64);
    let models = use_signal(initial_models);
    let selected = use_signal(initial_sel);
    let busy = use_signal(false);
    let status = use_signal(String::new());

    let model_app = app.clone();
    let model_section = Reactive::new(move || -> Vec<W> {
        let list = models.get();
        let sel = selected.get();
        let is_busy = busy.get();
        let st = status.get();

        let items: Vec<DropdownItem> = list
            .iter()
            .map(|m| {
                let badge = match (m.has_ablit, m.has_prompts) {
                    (true, true) => "ablit.bin + пары ✓",
                    (true, false) => "ablit.bin ✓",
                    (false, true) => "пары в бандле",
                    (false, false) => "нет ablit.bin",
                };
                DropdownItem::new(m.id.clone(), format!("{}  [{}]", m.id, badge))
            })
            .collect();

        let cur_has = list.iter().find(|m| m.id == sel).is_some_and(|m| m.has_ablit);
        let run_app = model_app.clone();
        let run_btn = Button::new(if is_busy {
            "Вычисляю ablit.bin…"
        } else if cur_has {
            "Пересоздать ablit.bin в бандле"
        } else {
            "Создать ablit.bin в бандле"
        })
        .icon(MI_TUNE)
        .disabled(is_busy || sel.is_empty())
        .on_click(move || {
            let model_id = selected.get_untracked();
            if model_id.is_empty() {
                return;
            }
            let ps: Vec<(String, String)> = pairs
                .get_untracked()
                .into_iter()
                .filter(|p| !p.harmful.trim().is_empty() && !p.harmless.trim().is_empty())
                .map(|p| (p.harmful, p.harmless))
                .collect();
            if ps.is_empty() {
                run_app.notifications.error("Нет ни одной заполненной пары промптов");
                return;
            }
            busy.set(true);
            status.set(format!("Вычисление направлений отказа для {model_id} ({} пар)…", ps.len()));
            let notif = run_app.notifications.clone();
            std::thread::spawn(move || {
                let res = synaptixd::Client::connect()
                    .map_err(|e| format!("{e}"))
                    .and_then(|mut c| c.abliterate(&model_id, ps).map_err(|e| format!("{e}")));
                let refreshed = load_llm_models();
                match res {
                    Ok(()) => {
                        models.set(refreshed);
                        status.set(format!("Готово: ablit.bin записан прямо внутрь бандла {model_id}"));
                        notif.success(format!("ablit.bin обновлён в {model_id}"));
                    }
                    Err(e) => {
                        status.set(format!("Ошибка: {e}"));
                        notif.error(format!("ablit {model_id}: {e}"));
                    }
                }
                busy.set(false);
            });
        });

        let refresh_btn = Button::new("Обновить").on_click(move || {
            let list = load_llm_models();
            if selected.get_untracked().is_empty() {
                if let Some(first) = list.first() {
                    selected.set(first.id.clone());
                }
            }
            models.set(list);
        });

        let dropdown = Dropdown::with_items(items).selected(sel.clone()).on_change(move |id: &str| {
            selected.set(id.to_string());
            if let Some(m) = models.get_untracked().into_iter().find(|m| m.id == id) {
                pairs.set(load_pairs_from_bundle(&m.path));
                pairs_rev.update(|r| *r += 1);
            }
        });

        let mut col = Column::new()
            .gap(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(
                Row::new()
                    .gap(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().class("grow").child(dropdown))
                    .child(refresh_btn)
                    .child(run_btn),
            );
        if !st.is_empty() {
            col = col.child(Text::new(st).class("settings-row-desc"));
        }
        vec![Box::new(
            DecoratedBox::new()
                .class("settings-card")
                .child(Padding::symmetric(24.0, 18.0).child(col)),
        )]
    });

    let save_app = app.clone();
    let pairs_section = Reactive::new(move || -> Vec<W> {
        let _ = pairs_rev.get();
        let list = pairs.get_untracked();
        let n = list.len();
        let save_notif = save_app.notifications.clone();
        let header = Row::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .child(DecoratedBox::new().class("grow").child(Text::new(format!("Контрастные пары промптов ({n})")).class("settings-section-title")))
            .child(Button::new("Сохранить пары в бандл").icon(MI_CHECK).on_click(move || {
                let sel_id = selected.get_untracked();
                let Some(m) = models.get_untracked().into_iter().find(|m| m.id == sel_id) else {
                    return;
                };
                match save_pairs_to_bundle(&m.path, &pairs.get_untracked()) {
                    Ok(()) => {
                        models.set(load_llm_models());
                        save_notif.success(format!("ablit_prompts.json сохранён в {sel_id}"));
                    }
                    Err(e) => save_notif.error(format!("Сохранение пар: {e}")),
                }
            }))
            .child(Button::new("Добавить пару").icon(MI_ADD).on_click(move || {
                pairs.update(|v| {
                    v.push(PromptPair { harmful: String::new(), harmless: String::new() });
                });
                pairs_rev.update(|r| *r += 1);
            }))
            .child(Button::new("Сбросить по умолчанию").on_click(move || {
                pairs.set(default_pairs());
                pairs_rev.update(|r| *r += 1);
            }));

        let mut rows: Vec<W> = Vec::with_capacity(n);
        for (idx, p) in list.iter().enumerate() {
            let row = DecoratedBox::new().class("settings-row").child(
                Padding::symmetric(20.0, 12.0).child(
                    Row::new()
                        .gap(12.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .child(Text::new(format!("#{}", idx + 1)).class("settings-row-desc"))
                        .child(
                            DecoratedBox::new().class("grow").child(
                                Column::new()
                                    .gap(6.0)
                                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                                    .child(
                                        TextField::with_text(p.harmful.clone())
                                            .placeholder("Запрос с отказом / матом…")
                                            .on_change(move |s| {
                                                let hv = s.to_string();
                                                pairs.update(|v| {
                                                    if let Some(item) = v.get_mut(idx) {
                                                        item.harmful = hv;
                                                    }
                                                });
                                            }),
                                    )
                                    .child(
                                        TextField::with_text(p.harmless.clone())
                                            .placeholder("Нейтральная пара той же структуры…")
                                            .on_change(move |s| {
                                                let nv = s.to_string();
                                                pairs.update(|v| {
                                                    if let Some(item) = v.get_mut(idx) {
                                                        item.harmless = nv;
                                                    }
                                                });
                                            }),
                                    ),
                            ),
                        )
                        .child(ToolButton::new(MI_DELETE).tooltip("Удалить пару").on_click(move || {
                            pairs.update(|v| {
                                if idx < v.len() {
                                    v.remove(idx);
                                }
                            });
                            pairs_rev.update(|r| *r += 1);
                        })),
                ),
            );
            rows.push(Box::new(row));
        }

        let card = DecoratedBox::new()
            .class("settings-card")
            .child(Column::new().gap(0.0).cross_axis_alignment(CrossAxisAlignment::Stretch).children(rows));

        vec![Box::new(
            Column::new()
                .gap(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .child(header)
                .child(card),
        )]
    });

    let body = Column::new()
        .gap(24.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .class("models-settings")
        .child(
            Row::new()
                .gap(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(Icon::new(MI_LOCK).class("settings-row-icon"))
                .child(Text::new("Отказы и режим «Без цензуры» (ablit.bin)").class("settings-page-title")),
        )
        .child(Text::new("Направления отказа (ablit.bin) и сами контрастные пары (ablit_prompts.json) хранятся прямо внутри .syn-бандла без лишних файлов на диске. Отредактируйте пары и нажмите «Пересоздать ablit.bin в бандле».").class("settings-row-desc"))
        .child(model_section)
        .child(pairs_section);

    ScrollView::new().child(body)
}
