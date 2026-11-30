use std::path::PathBuf;
use std::time::Duration;

use syn_netd::{
    AirDropDirection, AirDropPeer, AirDropStatus, AirDropTransfer, AirDropTransferState,
    airdrop as net_airdrop,
};
use syngui::async_runtime::run_on_main_thread;
use syngui::prelude::*;

use super::{W, boxed};
use crate::{model, ops, state};

#[derive(Clone, Debug, PartialEq)]
enum UiPhase {
    Loading,
    Disabled,
    Error(String),
    Browsing { peers: Vec<AirDropPeer> },
    Ready { peers: Vec<AirDropPeer> },
    Sending { peer: String, tr: Option<AirDropTransfer> },
}

fn close_and_stop() {
    state::ctx().dialog.set(None);
    std::thread::spawn(|| {
        let _ = net_airdrop::stop_session();
    });
}

fn start_browse(phase: RwSignal<UiPhase>) {
    phase.set(UiPhase::Browsing { peers: Vec::new() });
    std::thread::spawn(move || {
        match net_airdrop::status() {
            Ok(st) if !st.config.enabled => {
                run_on_main_thread(move || phase.set(UiPhase::Disabled));
                return;
            }
            Err(e) => {
                let msg = e.to_string();
                run_on_main_thread(move || phase.set(UiPhase::Error(msg)));
                return;
            }
            Ok(_) => {}
        }
        match net_airdrop::browse(8) {
            Ok(st) => {
                let peers = st.peers;
                run_on_main_thread(move || phase.set(UiPhase::Ready { peers }));
            }
            Err(e) => {
                let msg = e.to_string();
                run_on_main_thread(move || phase.set(UiPhase::Error(msg)));
            }
        }
    });
}

fn start_send(phase: RwSignal<UiPhase>, peer: AirDropPeer, paths: Vec<PathBuf>) {
    let peer_name = peer.name.clone();
    phase.set(UiPhase::Sending {
        peer: peer_name.clone(),
        tr: None,
    });
    let str_paths: Vec<String> = paths
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    std::thread::spawn(move || {
        let st = match net_airdrop::send(peer.id.clone(), str_paths) {
            Ok(s) => s,
            Err(e) => {
                let msg = e.to_string();
                run_on_main_thread(move || phase.set(UiPhase::Error(msg)));
                return;
            }
        };
        let target_id = latest_outgoing_id(&st);
        loop {
            std::thread::sleep(Duration::from_millis(400));
            let Ok(cur) = net_airdrop::status() else { break };
            let tr = cur
                .transfers
                .into_iter()
                .find(|t| t.direction == AirDropDirection::Outgoing && Some(t.id) == target_id);
            let finished = tr.as_ref().is_some_and(|t| {
                matches!(
                    t.state,
                    AirDropTransferState::Done
                        | AirDropTransferState::Declined
                        | AirDropTransferState::Failed
                )
            });
            let pn = peer_name.clone();
            run_on_main_thread(move || {
                phase.set(UiPhase::Sending { peer: pn, tr });
            });
            if finished {
                break;
            }
        }
    });
}

fn latest_outgoing_id(st: &AirDropStatus) -> Option<u64> {
    st.transfers
        .iter()
        .find(|t| t.direction == AirDropDirection::Outgoing)
        .map(|t| t.id)
}

fn names_summary(paths: &[PathBuf]) -> String {
    if paths.len() == 1 {
        format!("«{}»", ops::name_of(&paths[0]))
    } else {
        model::format_count(paths.len() as u32)
    }
}

pub fn send_dialog(paths: Vec<PathBuf>) -> W {
    let phase = use_signal(UiPhase::Loading);
    start_browse(phase);
    let summary = names_summary(&paths);
    let paths_send = paths.clone();

    let content = Reactive::new(move || -> Vec<W> {
        let cur = phase.get();
        let mut body_col = Column::new()
            .gap(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(Text::new(t!("Отправка: {v}", v = summary)).class("dialog-text"));
        let mut btns: Vec<W> = Vec::new();

        match cur {
            UiPhase::Loading | UiPhase::Browsing { .. } => {
                body_col = body_col.child(
                    Text::new(t!("Поиск устройств Apple поблизости…\nВключите на iPhone или Mac «AirDrop → Для всех на 10 минут»."))
                        .class("dialog-sub"),
                );
                btns.push(boxed(
                    Button::new(t!("Отмена"))
                        .class("btn")
                        .on_click(close_and_stop),
                ));
            }
            UiPhase::Disabled => {
                body_col = body_col.child(
                    Text::new(t!("Функция AirDrop выключена. Включите её в «Параметры → AirDrop»."))
                        .class("dialog-sub"),
                );
                btns.push(boxed(
                    Button::new(t!("Открыть параметры"))
                        .class("btn btn-primary")
                        .on_click(|| {
                            let _ = std::process::Command::new("synsettings").arg("airdrop").spawn();
                            close_and_stop();
                        }),
                ));
                btns.push(boxed(
                    Button::new(t!("Закрыть"))
                        .class("btn")
                        .on_click(close_and_stop),
                ));
            }
            UiPhase::Error(err) => {
                body_col = body_col.child(Text::new(err).class("dialog-sub"));
                btns.push(boxed(
                    Button::new(t!("Повторить"))
                        .class("btn btn-primary")
                        .on_click(move || start_browse(phase)),
                ));
                btns.push(boxed(
                    Button::new(t!("Закрыть"))
                        .class("btn")
                        .on_click(close_and_stop),
                ));
            }
            UiPhase::Ready { peers } => {
                if peers.is_empty() {
                    body_col = body_col.child(
                        Text::new(t!("Устройства не найдены. Убедитесь, что экран iPhone разблокирован и выбран режим «Для всех»."))
                            .class("dialog-sub"),
                    );
                } else {
                    let mut list = Column::new().gap(6.0).cross_axis_alignment(CrossAxisAlignment::Stretch);
                    for peer in peers {
                        let p_send = peer.clone();
                        let ps = paths_send.clone();
                        let row = Row::new()
                            .gap(10.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .child(Text::new(peer.name.clone()).class("dialog-text"))
                            .child(DecoratedBox::new().class("grow"))
                            .child(
                                Button::new(t!("Отправить"))
                                    .class("btn btn-primary")
                                    .on_click(move || start_send(phase, p_send.clone(), ps.clone())),
                            );
                        list = list.child(row);
                    }
                    body_col = body_col.child(list);
                }
                btns.push(boxed(
                    Button::new(t!("Обновить"))
                        .class("btn")
                        .on_click(move || start_browse(phase)),
                ));
                btns.push(boxed(
                    Button::new(t!("Закрыть"))
                        .class("btn")
                        .on_click(close_and_stop),
                ));
            }
            UiPhase::Sending { peer, tr } => {
                let msg = match tr {
                    None | Some(AirDropTransfer { state: AirDropTransferState::Waiting, .. }) => {
                        t!("Ожидание подтверждения на «{p}»…", p = peer)
                    }
                    Some(AirDropTransfer {
                        state: AirDropTransferState::Running,
                        done_bytes,
                        total_bytes,
                        ..
                    }) => {
                        if total_bytes > 0 {
                            let pct = (done_bytes as f64 / total_bytes as f64 * 100.0).min(100.0).round() as u32;
                            t!("Отправка на «{p}»: {pct}%", p = peer, pct = pct)
                        } else {
                            t!("Отправка на «{p}»…", p = peer)
                        }
                    }
                    Some(AirDropTransfer { state: AirDropTransferState::Done, .. }) => {
                        t!("Отправлено на «{p}».", p = peer)
                    }
                    Some(AirDropTransfer { state: AirDropTransferState::Declined, .. }) => {
                        t!("«{p}» отклонил передачу.", p = peer)
                    }
                    Some(AirDropTransfer {
                        state: AirDropTransferState::Failed,
                        error,
                        ..
                    }) => error.unwrap_or_else(|| t!("Не удалось отправить файлы.")),
                };
                body_col = body_col.child(Text::new(msg).class("dialog-sub"));
                btns.push(boxed(
                    Button::new(t!("Закрыть"))
                        .class("btn btn-primary")
                        .on_click(close_and_stop),
                ));
            }
        }

        let mut btn_row = Row::new()
            .gap(8.0)
            .main_axis_alignment(MainAxisAlignment::End)
            .child(DecoratedBox::new().class("grow"));
        for b in btns {
            btn_row = btn_row.child(b);
        }

        let mut card = DecoratedBox::new().class("dialog");
        if state::is_phone() {
            let vw = syngui::viewport::viewport_size().get_untracked().width;
            card = card.style("width", (vw - 24.0).clamp(240.0, 480.0));
        }
        vec![boxed(
            card.child(
                Column::new()
                    .gap(14.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(Text::new("AirDrop").class("dialog-title"))
                    .child(body_col)
                    .child(btn_row),
            ),
        )]
    });

    boxed(content)
}
