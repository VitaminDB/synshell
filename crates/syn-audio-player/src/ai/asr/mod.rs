use std::path::Path;

use synaptixd::{Client, ModelKind, Transcript};

use crate::state::CancelSlot;

pub const DEFAULT_ASR_MODEL: &str = "gigaam-v4-ctc";
const FALLBACK_ASR_MODEL: &str = "gigaam-v3";

fn pick_asr_model(client: &mut Client, preferred: &str) -> Result<String, String> {
    let list = client.list().map_err(|e| e.to_string())?;
    if !preferred.trim().is_empty() && list.iter().any(|m| m.id == preferred) {
        return Ok(preferred.to_string());
    }
    if list.iter().any(|m| m.id == DEFAULT_ASR_MODEL) {
        return Ok(DEFAULT_ASR_MODEL.to_string());
    }
    if list.iter().any(|m| m.id == FALLBACK_ASR_MODEL) {
        return Ok(FALLBACK_ASR_MODEL.to_string());
    }
    if let Some(m) = list.iter().find(|m| matches!(m.kind, ModelKind::Asr)) {
        return Ok(m.id.clone());
    }
    Err(format!("ASR-модель «{preferred}» не найдена в synaptixd"))
}

fn format_transcript(tr: &Transcript) -> String {
    if !tr.segments.is_empty() {
        let mut out = String::new();
        let mut prev_end: Option<f32> = None;
        for seg in &tr.segments {
            let line = seg.text.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(pe) = prev_end {
                if seg.start - pe > 3.5 {
                    out.push_str("\n\n");
                } else {
                    out.push('\n');
                }
            }
            out.push_str(line);
            prev_end = Some(seg.end);
        }
        let trimmed = out.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    tr.text.trim().to_string()
}

pub fn transcribe_audio(
    audio_path: &Path,
    preferred_model: &str,
    cancel: &CancelSlot,
) -> Result<String, String> {
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }
    let s = audio_path.to_string_lossy();
    let dur = syngui::video::probe_audio(&s)
        .map(|m| m.duration_sec)
        .unwrap_or(0.0);
    let len = if dur > 600.0 { Some(360.0) } else { None };
    let pcm = syngui::video::decode_audio(&s, 0.0, len, 16_000, 1)
        .map_err(|e| format!("ASR decode: {e}"))?;
    if pcm.is_empty() {
        return Ok(String::new());
    }
    if cancel.is_cancelled() {
        return Err("Отменено".into());
    }

    let mut client = Client::connect().map_err(|e| format!("synaptixd: {e}"))?;
    let model = pick_asr_model(&mut client, preferred_model)?;
    let tr = client
        .transcribe(&model, &pcm, 16_000, None)
        .map_err(|e| format!("ASR ({model}): {e}"))?;
    let text = format_transcript(&tr);
    tracing::info!(
        "asr model={} file={} samples={} segments={} text_len={}\n{}",
        model,
        audio_path.display(),
        pcm.len(),
        tr.segments.len(),
        text.len(),
        text
    );
    Ok(text)
}
