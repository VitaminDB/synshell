use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use syngui::async_runtime::run_on_main_thread;
use syngui::core::sync::Mutex;
use syngui::video::AudioFilePlayer;

use crate::library;
use crate::state::{Repeat, Shared, St};

static SEEKING: AtomicBool = AtomicBool::new(false);
static SEEK_GEN: AtomicU64 = AtomicU64::new(0);
static OPEN_GEN: AtomicU64 = AtomicU64::new(0);

pub fn play_path(st: St, path: PathBuf) {
    let gen = OPEN_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    if let Some(old) = st.player.get_untracked() {
        st.player.set(None);
        std::thread::spawn(move || drop(old));
    }
    st.current.set(Some(path.clone()));
    st.queue.update(|q| {
        if !q.contains(&path) {
            q.push(path.clone());
        }
    });
    let mut consumed_radio = false;
    st.radio.update(|r| {
        let before = r.ready_queue.len();
        r.ready_queue.retain(|p| p != &path);
        consumed_radio = r.ready_queue.len() < before;
    });
    if consumed_radio {
        crate::ai::generate::maybe_pregenerate_next(st);
    }
    st.opening.set(true);
    st.error.set(None);
    st.pos.set(0.0);
    st.cover.set(None);
    std::thread::Builder::new()
        .name("sap-open".into())
        .spawn(move || {
            let r = AudioFilePlayer::open(&path.to_string_lossy());
            run_on_main_thread(move || {
                if OPEN_GEN.load(Ordering::Acquire) != gen {
                    if let Ok(p) = r {
                        std::thread::spawn(move || drop(p));
                    }
                    return;
                }
                st.opening.set(false);
                match r {
                    Ok(p) => {
                        let m = p.meta().clone();
                        st.dur.set(m.duration_sec);
                        st.cover.set(m.cover.map(Arc::new));
                        st.paused.set(false);
                        st.tracks.update(|v| {
                            if let Some(t) = v.iter_mut().find(|t| t.path == path) {
                                if let Some(title) = m.title.clone() {
                                    if !t.ai_generated {
                                        t.title = title;
                                    }
                                }
                                t.artist = m.artist.clone().or(t.artist.take());
                                t.album = m.album.clone().or(t.album.take());
                                if m.duration_sec > 0.0 {
                                    t.duration = m.duration_sec;
                                }
                                t.probed = true;
                            }
                        });
                        st.player.set(Some(Shared(Arc::new(Mutex::new(p)))));
                    }
                    Err(e) => {
                        tracing::warn!("{}: {e}", path.display());
                        st.paused.set(true);
                        st.error.set(Some(format!(
                            "{}: {e}",
                            path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
                        )));
                    }
                }
            });
        })
        .ok();
}

pub fn play_with_queue(st: St, queue: Vec<PathBuf>, start: PathBuf) {
    st.queue.set(queue);
    play_path(st, start);
}

pub fn toggle_pause(st: St) {
    let Some(s) = st.player.get_untracked() else {
        if let Some(p) = st.current.get_untracked() {
            play_path(st, p);
        } else if let Some(first) = st.tracks.get_untracked().first() {
            play_path(st, first.path.clone());
        }
        return;
    };
    let mut p = s.0.lock().unwrap_or_else(|e| e.into_inner());
    if p.is_ended() {
        drop(p);
        seek_commit(st, 0.0);
        return;
    }
    if p.is_paused() {
        p.play();
    } else {
        p.pause();
    }
    st.paused.set(p.is_paused());
}

pub fn seek_drag(st: St, sec: f64) {
    SEEKING.store(true, Ordering::Release);
    st.pos.set(sec);
    let gen = SEEK_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        if SEEK_GEN.load(Ordering::Acquire) != gen {
            return;
        }
        run_on_main_thread(move || do_seek(st, sec, gen));
    });
}

pub fn seek_commit(st: St, sec: f64) {
    let gen = SEEK_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    st.pos.set(sec);
    do_seek(st, sec, gen);
}

fn do_seek(st: St, sec: f64, gen: u64) {
    let Some(s) = st.player.get_untracked() else {
        SEEKING.store(false, Ordering::Release);
        return;
    };
    std::thread::Builder::new()
        .name("sap-seek".into())
        .spawn(move || {
            let _ = s.0.lock().unwrap_or_else(|e| e.into_inner()).seek(sec);
            if SEEK_GEN.load(Ordering::Acquire) == gen {
                SEEKING.store(false, Ordering::Release);
            }
        })
        .ok();
}

pub fn step(st: St, delta: isize, auto: bool) {
    if delta > 0 {
        let mut next_radio: Option<PathBuf> = None;
        st.radio.update(|r| {
            if !r.ready_queue.is_empty() {
                next_radio = Some(r.ready_queue.remove(0));
            }
        });
        if let Some(p) = next_radio {
            play_path(st, p);
            crate::ai::generate::maybe_pregenerate_next(st);
            return;
        }
    }

    let q = st.queue.get_untracked();
    let list: Vec<PathBuf> = if !q.is_empty() {
        q
    } else {
        st.tracks.get_untracked().into_iter().map(|t| t.path).collect()
    };
    if list.is_empty() {
        return;
    }

    if delta < 0 && !auto && st.pos.get_untracked() > 3.0 {
        seek_commit(st, 0.0);
        return;
    }

    let rep = st.repeat.get_untracked();
    if auto && rep == Repeat::One {
        if let Some(p) = st.current.get_untracked() {
            play_path(st, p);
        }
        return;
    }

    if st.shuffle.get_untracked() && list.len() > 1 && delta > 0 {
        let cur = st.current.get_untracked();
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as usize)
            .unwrap_or(1);
        let mut idx = seed % list.len();
        if cur.as_ref() == Some(&list[idx]) {
            idx = (idx + 1) % list.len();
        }
        play_path(st, list[idx].clone());
        return;
    }

    let cur = st.current.get_untracked();
    let i = cur
        .as_ref()
        .and_then(|c| list.iter().position(|p| p == c))
        .unwrap_or(0) as isize;
    let n = list.len() as isize;
    let j = i + delta;
    let next = if j < 0 {
        if rep == Repeat::All {
            n - 1
        } else {
            0
        }
    } else if j >= n {
        if rep == Repeat::All || !auto {
            0
        } else {
            st.paused.set(true);
            return;
        }
    } else {
        j
    };
    play_path(st, list[next as usize].clone());
}

pub fn start_ticker(st: St) {
    std::thread::Builder::new()
        .name("sap-tick".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(200));
            run_on_main_thread(move || {
                let Some(s) = st.player.get_untracked() else {
                    return;
                };
                let (pos, eof) = {
                    let p = s.0.lock().unwrap_or_else(|e| e.into_inner());
                    (p.position_sec(), p.is_ended())
                };
                if !SEEKING.load(Ordering::Acquire) && (pos - st.pos.get_untracked()).abs() > 0.05 {
                    st.pos.set(pos);
                }
                if eof && !st.paused.get_untracked() {
                    step(st, 1, true);
                }
            });
        })
        .ok();
}

pub fn rescan(st: St) {
    st.scanning.set(true);
    std::thread::Builder::new()
        .name("sap-scan".into())
        .spawn(move || {
            let tracks = library::scan();
            let paths: Vec<PathBuf> = tracks.iter().map(|t| t.path.clone()).collect();
            run_on_main_thread(move || {
                st.tracks.set(tracks);
                st.scanning.set(false);
                probe_all(st, paths);
            });
        })
        .ok();
}

pub fn probe_all(st: St, paths: Vec<PathBuf>) {
    std::thread::Builder::new()
        .name("sap-probe".into())
        .spawn(move || {
            type ProbeEntry = (PathBuf, Option<String>, Option<String>, Option<String>, f64);
            let mut batch: Vec<ProbeEntry> = Vec::with_capacity(24);
            let flush = |batch: &mut Vec<ProbeEntry>| {
                if batch.is_empty() {
                    return;
                }
                let items = std::mem::take(batch);
                run_on_main_thread(move || {
                    st.tracks.update(|v| {
                        for (path, title, artist, album, dur) in items {
                            if let Some(t) = v.iter_mut().find(|t| t.path == path) {
                                if let Some(ti) = title {
                                    if !t.ai_generated {
                                        t.title = ti;
                                    }
                                }
                                if t.artist.is_none() {
                                    t.artist = artist;
                                }
                                t.album = album;
                                if dur > 0.0 {
                                    t.duration = dur;
                                }
                                t.probed = true;
                            }
                        }
                    });
                });
            };
            for path in paths {
                match syngui::video::probe_audio(&path.to_string_lossy()) {
                    Ok(m) => batch.push((path, m.title, m.artist, m.album, m.duration_sec)),
                    Err(_) => batch.push((path, None, None, None, 0.0)),
                }
                if batch.len() >= 20 {
                    flush(&mut batch);
                }
            }
            flush(&mut batch);
        })
        .ok();
}
