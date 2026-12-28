//! `--bench`: декодирование файла полным ходом (кадры в RGBA, с `--yuv` — в YUV, как при показе) без окна и звука —
//! проверка аппаратного декодера и его скорости.

use std::time::{Duration, Instant};

use syngui::video::{HwAccel, VideoDecoder};

/// `yuv` — кадры в YUV для шейдера (как при показе в окне), иначе swscale в RGBA.
pub fn run(file: &str, hw: HwAccel, yuv: bool, dlss: bool) -> i32 {
    let t0 = Instant::now();
    let mut dec = match VideoDecoder::open_with_hwaccel(file, hw) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{file}: {e}");
            return 1;
        }
    };
    // звук не нужен — канал забираем и бросаем, чтобы декодер не ждал его
    drop(dec.take_audio_rx());
    dec.set_yuv_frames(yuv);
    let filter = if dlss {
        match crate::dlss::DlssFilter::new("syn-video-player --bench") {
            Ok(f) => {
                if let Err(e) = f.ready() {
                    eprintln!("DLSS 5: {}", crate::dlss::reason(&e));
                    return 1;
                }
                dec.set_frame_filter(Some(f.clone()));
                Some(f)
            }
            Err(e) => {
                eprintln!("DLSS 5: {e}");
                return 1;
            }
        }
    } else {
        None
    };
    // SVP_BENCH_SMOOTH=x2|60|120 — через «плавность» без нейросетей (кадров на выходе больше)
    let smooth = std::env::var("SVP_BENCH_SMOOTH").ok().map(|m| {
        let f = crate::smooth::SmoothFilter::new(crate::smooth::target_of(&m));
        dec.set_frame_filter(Some(f.clone()));
        f
    });
    // SVP_BENCH_SR=<id модели>|auto — через «Чёткость» (увеличение нейросетью)
    let sr = match std::env::var("SVP_BENCH_SR") {
        Ok(id) => {
            let id = if id == "auto" { "" } else { id.as_str() };
            let Some(m) = crate::neural::pick(id, dec.meta().height, false) else {
                eprintln!("увеличение: модели не установлены");
                return 1;
            };
            println!("увеличение: {}", m.title());
            let f = crate::neural::UpscaleFilter::new(m);
            dec.set_frame_filter(Some(f.clone()));
            Some(f)
        }
        Err(_) => None,
    };
    let meta = dec.meta().clone();
    println!("{file}: {}x{} {:.1} с", meta.width, meta.height, meta.duration_sec);
    let cpu0 = cpu_time();
    let mut frames = 0u64;
    let mut first: Option<Duration> = None;
    let mut last_pts = 0.0;
    let mut seek_at: Option<(Instant, u64)> = None;
    // SVP_BENCH_FRAMES=N — остановиться после N кадров (фильм целиком — долго)
    let limit: u64 = std::env::var("SVP_BENCH_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(u64::MAX);
    loop {
        if frames >= limit {
            break;
        }
        match dec.try_recv_video() {
            Ok(f) => {
                if first.is_none() {
                    first = Some(t0.elapsed());
                }
                frames += 1;
                last_pts = f.pts_sec;
                // SVP_BENCH_DUMP=кадр.png — сохранить 90-й кадр (с --dlss — ответ модели)
                if frames == 90 {
                    if let Some(p) = std::env::var_os("SVP_BENCH_DUMP") {
                        if !f.rgba.is_empty() {
                            let n = f.width as usize * f.height as usize * 4;
                            let _ = image::save_buffer(&p, &f.rgba[..n], f.width, f.height, image::ExtendedColorType::Rgba8);
                        }
                    }
                }
                if let Some(d) = filter.as_ref().filter(|_| frames % 60 == 0) {
                    println!("кадр {frames}: DLSS 5 {:?}", d.status());
                }
                // перемотка на середину: проверка сброса декодера
                if frames == 30 && meta.duration_sec > 2.0 && std::env::var_os("SVP_BENCH_NOSEEK").is_none() {
                    let to = meta.duration_sec / 2.0;
                    println!("перемотка на {to:.2} с с {:.2} с", f.pts_sec);
                    dec.seek(to);
                    seek_at = Some((Instant::now(), f.seek_generation));
                }
                if let Some((t, gen)) = seek_at {
                    if f.seek_generation != gen {
                        println!("после перемотки: кадр {:.2} с через {} мс", f.pts_sec, t.elapsed().as_millis());
                        seek_at = None;
                    }
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                if dec.reached_eof() {
                    // хвост очереди
                    std::thread::sleep(Duration::from_millis(50));
                    if dec.try_recv_video().is_err() {
                        break;
                    }
                    frames += 1;
                    continue;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
        }
    }
    if let Some(f) = &smooth {
        println!("плавность: {:?}", f.status());
    }
    if let Some(f) = &sr {
        println!("увеличение: {:?}", f.status());
    }
    if let Some(f) = &filter {
        println!("DLSS 5: {:?}", f.status());
        // видеопрофиль — в video.ini, в общую память — настройки игр
        f.release();
    }
    let wall = t0.elapsed().as_secs_f64();
    let cpu = cpu_time() - cpu0;
    println!(
        "кадров {frames} (последний pts {last_pts:.2} с) за {wall:.2} с — {:.0} кадр/с; первый кадр через {} мс; процессор {cpu:.2} с ({:.0}% одного ядра)",
        frames as f64 / wall,
        first.map(|d| d.as_millis()).unwrap_or(0),
        cpu / wall * 100.0
    );
    0
}

fn cpu_time() -> f64 {
    // SAFETY: getrusage заполняет структуру целиком.
    let r = unsafe {
        let mut r: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut r);
        r
    };
    let tv = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    tv(r.ru_utime) + tv(r.ru_stime)
}
