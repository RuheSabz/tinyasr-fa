//! رشته پس‌زمینه پردازش صوت با TinyASR:
//! - استریم زنده (Partial: open + tail)
//! - بررسی گذر دوم (بازکدگذاری با کانتکست کامل در Event::Commit و پایان جلسه)
//! - تایم‌اوت سکوت 15 ثانیه‌ای برای توقف خودکار ضبط
//! - ارسال متن به کادر درون‌برنامه‌ای یا تایپ مستقیم جهانی در ویندوز

use crate::audio::MicCapture;
use crate::config::DirectTypingMethod;
use crate::input_sim;
use crate::models::ModelPaths;
use crossbeam_channel::{bounded, Receiver, Sender};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypingMode {
    /// نمایش در کادر متن درون‌برنامه‌ای
    InAppTextBox,
    /// تایپ مستقیم در پنجره فعال ویندوز
    DirectGlobal,
}

#[derive(Debug, Clone)]
pub struct SessionParams {
    pub mode: TypingMode,
    pub language: String,
    pub silence_timeout_secs: u64,
    pub energy_threshold: f32,
    pub direct_typing_method: DirectTypingMethod,
    pub direct_live_replace: bool,
    pub threads: usize,
}

#[derive(Debug, Clone)]
pub enum AsrEvent {
    Status(String),
    SessionStarted { mode: TypingMode },
    /// پیش‌نمایش زنده حین صحبت (open = بازکدگذاری‌شده با کانتکست کامل، tail = جریان سریع)
    PartialText { open: String, tail: String },
    /// متن نهایی یک جمله پس از گذر دوم و تشخیص پایان جمله (VAD/EOU)
    CommitText(String),
    /// جایگزینی کل متن نهایی در پایان جلسه (در صورت ارسال Event::Replace توسط TinyASR)
    ReplaceAll(String),
    /// سطح لحظه‌ای صدای میکروفون (0.0 تا 1.0)
    AudioLevel(f32),
    /// ثانیه‌های باقی‌مانده تا پایان خودکار بر اثر سکوت
    SilenceCountdown { elapsed_secs: f32, timeout_secs: u64 },
    /// پایان جلسه (توسط کاربر یا پس از 15 ثانیه سکوت)
    SessionEnded { reason: String },
    Error(String),
}

pub struct AsrWorker {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AsrWorker {
    pub fn start(
        model_paths: ModelPaths,
        params: SessionParams,
        ui_tx: Sender<AsrEvent>,
    ) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = stop_flag.clone();

        let handle = thread::spawn(move || {
            run_session(model_paths, params, stop_thread, ui_tx);
        });

        Self {
            stop_flag,
            handle: Some(handle),
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }

}

impl Drop for AsrWorker {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

/// چسباندن کلمات TinyASR با رعایت پرچم `join`
pub fn join_words(words: &[tinyasr::Word]) -> String {
    let mut out = String::new();
    for w in words {
        let t = w.text.trim();
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(t);
    }
    out
}

fn calc_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

fn run_session(
    paths: ModelPaths,
    params: SessionParams,
    stop_flag: Arc<AtomicBool>,
    ui_tx: Sender<AsrEvent>,
) {
    let _ = ui_tx.send(AsrEvent::Status("در حال بارگذاری مدل TinyASR...".into()));

    let asr_bytes = match fs::read(&paths.asr_path) {
        Ok(b) => b,
        Err(e) => {
            let _ = ui_tx.send(AsrEvent::Error(format!(
                "خطا در خواندن فایل مدل ASR ({}): {e}",
                paths.asr_path.display()
            )));
            return;
        }
    };
    let vad_bytes = match fs::read(&paths.vad_path) {
        Ok(b) => b,
        Err(e) => {
            let _ = ui_tx.send(AsrEvent::Error(format!(
                "خطا در خواندن فایل Silero VAD ({}): {e}",
                paths.vad_path.display()
            )));
            return;
        }
    };

    let mut models = match tinyasr::Models::load(tinyasr::Files {
        asr: &asr_bytes,
        vad: &vad_bytes,
    }) {
        Ok(m) => m,
        Err(e) => {
            let _ = ui_tx.send(AsrEvent::Error(format!(
                "خطا در بارگذاری مدل‌ها در موتور TinyASR: {e}"
            )));
            return;
        }
    };

    // تنظیم تعداد رشته‌های پردازشی CPU
    if params.threads > 1 {
        models.set_threads(params.threads);
    }

    // انتخاب دقیق یک زبان موجود در مدل (TinyASR در هر جلسه فقط یک زبان می‌پذیرد)
    let available = models.langs();
    let chosen_lang = if available.iter().any(|&l| l == params.language) {
        params.language.clone()
    } else if available.iter().any(|&l| l == "fa") {
        "fa".to_string()
    } else {
        available
            .first()
            .copied()
            .unwrap_or("fa")
            .to_string()
    };

    let mut session = match tinyasr::Session::new(&models, &chosen_lang, tinyasr::Options::default())
    {
        Ok(s) => s,
        Err(e) => {
            let _ = ui_tx.send(AsrEvent::Error(format!(
                "خطا در ایجاد جلسه تشخیص گفتار برای زبان «{chosen_lang}»: {e}"
            )));
            return;
        }
    };

    // راه‌اندازی میکروفون
    let (audio_tx, audio_rx): (Sender<Vec<f32>>, Receiver<Vec<f32>>) = bounded(64);
    let mic = match MicCapture::start(audio_tx) {
        Ok(m) => m,
        Err(e) => {
            let _ = ui_tx.send(AsrEvent::Error(e));
            return;
        }
    };

    let _ = ui_tx.send(AsrEvent::SessionStarted { mode: params.mode });

    let timeout = Duration::from_secs(params.silence_timeout_secs.max(3));
    let mut last_speech = Instant::now();
    let mut end_reason = "ضبط توسط کاربر متوقف شد.".to_string();

    // بافر صوتی جمله جاری برای ردیابی وضعیت گذر دوم
    let mut utterance_audio: Vec<f32> = Vec::with_capacity(16_000 * 10);
    // تعداد کاراکترهای درج‌شده موقت در حالت تایپ مستقیم (در صورت فعال بودن جایگزینی زنده)
    let mut direct_partial_chars: usize = 0;

    // تجمیع تکه‌های میکروفون در قطعات ~160ms (2560 نمونه در 16kHz)
    let mut pending_pcm: Vec<f32> = Vec::with_capacity(4096);
    let chunk_target = 2560usize;

    while !stop_flag.load(Ordering::Relaxed) {
        match audio_rx.recv_timeout(Duration::from_millis(80)) {
            Ok(samples) => {
                let rms = calc_rms(&samples);
                let _ = ui_tx.send(AsrEvent::AudioLevel((rms * 8.0).clamp(0.0, 1.0)));

                if rms >= params.energy_threshold {
                    last_speech = Instant::now();
                }
                pending_pcm.extend_from_slice(&samples);
                utterance_audio.extend_from_slice(&samples);
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                end_reason = "ارتباط با میکروفون قطع شد.".to_string();
                break;
            }
        }

        if pending_pcm.len() >= chunk_target {
            let chunk: Vec<f32> = pending_pcm.drain(..).collect();
            let events = session.push(&chunk);
            let mut saw_text = false;
            handle_tinyasr_events(
                events,
                &params,
                &ui_tx,
                &mut direct_partial_chars,
                &mut saw_text,
                &mut utterance_audio,
            );
            if saw_text {
                last_speech = Instant::now();
            }
        }

        // بررسی تایم‌اوت سکوت 15 ثانیه‌ای
        let elapsed = last_speech.elapsed();
        let _ = ui_tx.send(AsrEvent::SilenceCountdown {
            elapsed_secs: elapsed.as_secs_f32(),
            timeout_secs: params.silence_timeout_secs,
        });

        if elapsed >= timeout {
            end_reason = format!(
                "پس از {} ثانیه سکوت، ضبط به‌طور خودکار پایان یافت.",
                params.silence_timeout_secs
            );
            break;
        }
    }

    // توقف میکروفون و پردازش آخرین نمونه‌های باقی‌مانده
    mic.stop();

    if !pending_pcm.is_empty() {
        let events = session.push(&pending_pcm);
        let mut saw_text = false;
        handle_tinyasr_events(
            events,
            &params,
            &ui_tx,
            &mut direct_partial_chars,
            &mut saw_text,
            &mut utterance_audio,
        );
    }

    // گذر دوم نهایی در پایان جلسه (finish)
    let _ = ui_tx.send(AsrEvent::Status("در حال بررسی نهایی (گذر دوم)...".into()));
    let finish_events = session.finish();
    let mut saw_text = false;
    handle_tinyasr_events(
        finish_events,
        &params,
        &ui_tx,
        &mut direct_partial_chars,
        &mut saw_text,
        &mut utterance_audio,
    );

    let _ = ui_tx.send(AsrEvent::SessionEnded { reason: end_reason });
}

fn handle_tinyasr_events(
    events: Vec<tinyasr::Event>,
    params: &SessionParams,
    ui_tx: &Sender<AsrEvent>,
    direct_partial_chars: &mut usize,
    saw_text: &mut bool,
    utterance_audio: &mut Vec<f32>,
) {
    for ev in events {
        match ev {
            tinyasr::Event::Partial { open, tail } => {
                let open_str = join_words(&open);
                let tail_str = join_words(&tail);
                let combined = match (open_str.is_empty(), tail_str.is_empty()) {
                    (false, false) => format!("{open_str} {tail_str}"),
                    (false, true) => open_str.clone(),
                    (true, false) => tail_str.clone(),
                    (true, true) => String::new(),
                };
                if !combined.is_empty() {
                    *saw_text = true;
                }
                let _ = ui_tx.send(AsrEvent::PartialText {
                    open: open_str,
                    tail: tail_str,
                });

                // حالت اختیاری جایگزینی زنده در تایپ مستقیم
                if params.mode == TypingMode::DirectGlobal && params.direct_live_replace {
                    if *direct_partial_chars > 0 {
                        let _ = input_sim::send_backspaces(*direct_partial_chars);
                    }
                    if !combined.is_empty() {
                        let _ = input_sim::type_text(&combined, params.direct_typing_method);
                        *direct_partial_chars = combined.chars().count();
                    } else {
                        *direct_partial_chars = 0;
                    }
                }
            }
            tinyasr::Event::Commit(words) => {
                let text = join_words(&words);
                utterance_audio.clear();
                if text.is_empty() {
                    continue;
                }
                *saw_text = true;
                let _ = ui_tx.send(AsrEvent::CommitText(text.clone()));

                if params.mode == TypingMode::DirectGlobal {
                    if *direct_partial_chars > 0 {
                        let _ = input_sim::send_backspaces(*direct_partial_chars);
                        *direct_partial_chars = 0;
                    }
                    let with_space = format!("{text} ");
                    if let Err(e) = input_sim::type_text(&with_space, params.direct_typing_method) {
                        let _ = ui_tx.send(AsrEvent::Error(e));
                    }
                }
            }
            tinyasr::Event::Replace(words) => {
                let text = join_words(&words);
                if !text.is_empty() {
                    *saw_text = true;
                    let _ = ui_tx.send(AsrEvent::ReplaceAll(text));
                }
            }
            tinyasr::Event::Language(_) | tinyasr::Event::Eou { .. } => {}
        }
    }
}
