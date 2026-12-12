//! Проверка DLSS Super Resolution без слоя: кадр RGBA8 из файла шлётся помощнику N раз с просьбой
//! ответить в размере OUT_W×OUT_H, последний ответ пишется в файл.
//!   cargo run --example sr_probe -- in.rgba W H OUT_W OUT_H out.rgba [N]
//! Если `in.rgba` содержит `%02d`, кадры берутся по номеру (последовательность N кадров).

use std::time::Duration;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let num = |i: usize| a[i].parse::<u32>().expect("число");
    let (w, h, ow, oh) = (num(2), num(3), num(4), num(5));
    let n: u32 = a.get(7).and_then(|s| s.parse().ok()).unwrap_or(30);
    let seq = a[1].contains("%02d");
    let frame = |i: u32| std::fs::read(if seq { a[1].replace("%02d", &format!("{i:02}")) } else { a[1].clone() }).expect("кадр");
    let c = syn_dlss::video::VideoClient::open_with("sr_probe", syn_dlss::config::Profile::Video).expect("канал");
    syn_dlss::filter::ensure_helper();
    let mut out = Vec::new();
    for i in 0..n {
        let rgba = frame(i);
        let r = c.process_scaled(w, h, (ow, oh), &rgba, Duration::from_secs(5), |ans| out = ans.to_vec());
        match r {
            Ok(t) => println!("кадр {i}: {:.1} мс (помощник {:.1})", t.total_ms, t.helper_ms),
            Err(e) => println!("кадр {i}: {e:?}"),
        }
    }
    let h = c.header();
    println!("sr_state={} answered={}x{}", h.sr_state.load(std::sync::atomic::Ordering::SeqCst), h.answered_w.load(std::sync::atomic::Ordering::SeqCst), h.answered_h.load(std::sync::atomic::Ordering::SeqCst));
    std::fs::write(&a[6], &out).expect("запись");
    c.release();
}
