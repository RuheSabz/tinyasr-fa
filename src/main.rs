#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod asr_worker;
mod audio;
mod config;
mod hotkey;
mod input_sim;
mod models;
mod persian_bidi;

use asr_worker::{AsrEvent, AsrWorker, SessionParams, TypingMode};
use config::{AppConfig, DirectTypingMethod};
use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use hotkey::HotkeyController;
use models::{ModelEvent, ModelPaths};
use persian_bidi::shape_rtl;
use std::path::PathBuf;
use std::thread;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([640.0, 560.0])
            .with_min_inner_size([480.0, 420.0])
            .with_title("TinyASR FA - دستیار تایپ صوتی فارسی"),
        ..Default::default()
    };

    eframe::run_native(
        "tinyasr-fa-desktop",
        options,
        Box::new(|cc| {
            setup_persian_fonts(&cc.egui_ctx);
            Ok(Box::new(TinyAsrApp::new(cc)))
        }),
    )
}

/// بارگذاری فونت دارای پشتیبانی کامل از حروف فارسی از سیستم ویندوز (یا فونت دلخواه کنار exe)
fn setup_persian_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let candidates = [
        PathBuf::from("Vazirmatn-Regular.ttf"),
        PathBuf::from("fonts/Vazirmatn-Regular.ttf"),
        PathBuf::from(r"C:\Windows\Fonts\tahoma.ttf"),
        PathBuf::from(r"C:\Windows\Fonts\segoeui.ttf"),
        PathBuf::from(r"C:\Windows\Fonts\arial.ttf"),
    ];

    for path in &candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "persian".to_owned(),
                egui::FontData::from_owned(bytes),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "persian".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "persian".to_owned());
            break;
        }
    }

    ctx.set_fonts(fonts);
}

struct TinyAsrApp {
    config: AppConfig,
    mode: TypingMode,
    show_settings: bool,

    // وضعیت مدل‌ها
    model_paths: Option<ModelPaths>,
    model_status: String,
    download_progress: Option<f32>,
    model_rx: Receiver<ModelEvent>,
    model_tx: Sender<ModelEvent>,
    is_downloading: bool,

    // وضعیت ضبط و ASR
    worker: Option<AsrWorker>,
    asr_rx: Receiver<AsrEvent>,
    asr_tx: Sender<AsrEvent>,
    is_recording: bool,
    status_message: String,
    error_message: Option<String>,
    audio_level: f32,
    silence_elapsed: f32,

    // متن‌های رونویسی‌شده (خام UTF-8 برای کپی و ویرایش صحیح)
    committed_text: String,
    partial_open: String,
    partial_tail: String,
    copy_feedback: Option<String>,

    // کلید میانبر سراسری (پیش‌فرض F9)
    hotkey_ctrl: Option<HotkeyController>,
    hotkey_id: Option<u32>,
    hotkey_input: String,
}

impl TinyAsrApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let config = AppConfig::load();
        let (model_tx, model_rx) = unbounded();
        let (asr_tx, asr_rx) = unbounded();

        let (hotkey_ctrl, hotkey_id, hk_err) = match HotkeyController::new(&config.hotkey) {
            Ok((ctrl, id)) => (Some(ctrl), Some(id), None),
            Err(e) => (None, None, Some(e)),
        };

        let mut app = Self {
            hotkey_input: config.hotkey.clone(),
            config,
            mode: TypingMode::InAppTextBox,
            show_settings: false,
            model_paths: None,
            model_status: "در حال بررسی فایل‌های مدل...".into(),
            download_progress: None,
            model_rx,
            model_tx,
            is_downloading: false,
            worker: None,
            asr_rx,
            asr_tx,
            is_recording: false,
            status_message: "آماده برای شروع".into(),
            error_message: hk_err,
            audio_level: 0.0,
            silence_elapsed: 0.0,
            committed_text: String::new(),
            partial_open: String::new(),
            partial_tail: String::new(),
            copy_feedback: None,
            hotkey_ctrl,
            hotkey_id,
        };

        app.check_or_download_models(true);
        app
    }

    fn check_or_download_models(&mut self, auto_download: bool) {
        if self.is_downloading {
            return;
        }
        let models_dir = self.config.resolved_models_dir();
        let tx = self.model_tx.clone();
        self.is_downloading = true;
        self.download_progress = None;
        self.error_message = None;
        self.model_status = "در حال بررسی یا دریافت مدل‌ها...".into();

        thread::spawn(move || {
            let res = models::ensure_models(&models_dir, auto_download, |ev| {
                let _ = tx.send(ev);
            });
            if let Err(e) = res {
                let _ = tx.send(ModelEvent::Error(e));
            }
        });
    }

    fn toggle_recording(&mut self, mode: TypingMode) {
        if self.is_recording {
            self.stop_recording();
        } else {
            self.mode = mode;
            self.start_recording();
        }
    }

    fn start_recording(&mut self) {
        let Some(paths) = self.model_paths.clone() else {
            self.error_message = Some(
                "مدل‌های en-fa.tzf و silero_vad.onnx هنوز آماده نیستند.".into(),
            );
            return;
        };

        self.error_message = None;
        self.partial_open.clear();
        self.partial_tail.clear();
        self.silence_elapsed = 0.0;

        let params = SessionParams {
            mode: self.mode,
            language: self.config.language.clone(),
            silence_timeout_secs: self.config.silence_timeout_secs,
            energy_threshold: self.config.energy_threshold,
            direct_typing_method: self.config.direct_typing_method,
            direct_live_replace: self.config.direct_live_replace,
            threads: self.config.threads,
        };

        let worker = AsrWorker::start(paths, params, self.asr_tx.clone());
        self.worker = Some(worker);
        self.is_recording = true;
        self.status_message = match self.mode {
            TypingMode::InAppTextBox => "در حال ضبط (حالت کادر متن درون‌برنامه‌ای)...".into(),
            TypingMode::DirectGlobal => "در حال ضبط و تایپ مستقیم در پنجره فعال...".into(),
        };
    }

    fn stop_recording(&mut self) {
        if let Some(mut w) = self.worker.take() {
            w.stop();
        }
        self.is_recording = false;
        self.audio_level = 0.0;
        self.partial_open.clear();
        self.partial_tail.clear();
        self.status_message = "ضبط متوقف شد.".into();
    }

    fn apply_hotkey(&mut self) {
        let spec = self.hotkey_input.trim().to_string();
        if let Some(ctrl) = self.hotkey_ctrl.as_mut() {
            match ctrl.register(&spec) {
                Ok(id) => {
                    self.hotkey_id = Some(id);
                    self.config.hotkey = spec;
                    let _ = self.config.save();
                    self.error_message = None;
                    self.status_message = format!("کلید میانبر به {} تغییر یافت.", self.config.hotkey);
                }
                Err(e) => self.error_message = Some(e),
            }
        } else {
            match HotkeyController::new(&spec) {
                Ok((ctrl, id)) => {
                    self.hotkey_ctrl = Some(ctrl);
                    self.hotkey_id = Some(id);
                    self.config.hotkey = spec;
                    let _ = self.config.save();
                    self.error_message = None;
                    self.status_message = format!("کلید میانبر {} فعال شد.", self.config.hotkey);
                }
                Err(e) => self.error_message = Some(e),
            }
        }
    }

    fn copy_text(&mut self) {
        let text = self.full_raw_text();
        if text.trim().is_empty() {
            return;
        }
        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)) {
            Ok(()) => self.copy_feedback = Some("متن با موفقیت کپی شد.".into()),
            Err(e) => self.error_message = Some(format!("خطا در کپی متن: {e}")),
        }
    }

    fn full_raw_text(&self) -> String {
        let mut out = self.committed_text.clone();
        let partial = self.combined_partial();
        if !partial.is_empty() {
            if !out.is_empty() && !out.ends_with(' ') && !out.ends_with('\n') {
                out.push(' ');
            }
            out.push_str(&partial);
        }
        out
    }

    fn combined_partial(&self) -> String {
        match (self.partial_open.is_empty(), self.partial_tail.is_empty()) {
            (false, false) => format!("{} {}", self.partial_open, self.partial_tail),
            (false, true) => self.partial_open.clone(),
            (true, false) => self.partial_tail.clone(),
            (true, true) => String::new(),
        }
    }

    fn poll_events(&mut self) {
        // رویدادهای مدل
        while let Ok(ev) = self.model_rx.try_recv() {
            match ev {
                ModelEvent::Status(msg) => self.model_status = msg,
                ModelEvent::Progress { file, fraction } => {
                    self.download_progress = Some(fraction);
                    self.model_status = format!(
                        "در حال دانلود {}: {}%",
                        file,
                        (fraction * 100.0) as i32
                    );
                }
                ModelEvent::Ready(paths) => {
                    self.is_downloading = false;
                    self.download_progress = None;
                    self.model_status = "مدل‌ها آماده و بارگذاری‌پذیر هستند.".into();
                    self.model_paths = Some(paths);
                }
                ModelEvent::Error(e) => {
                    self.is_downloading = false;
                    self.download_progress = None;
                    self.model_status = "مدل‌ها یافت نشدند.".into();
                    self.error_message = Some(e);
                }
            }
        }

        // رویدادهای ASR
        while let Ok(ev) = self.asr_rx.try_recv() {
            match ev {
                AsrEvent::Status(msg) => self.status_message = msg,
                AsrEvent::SessionStarted { mode } => {
                    self.is_recording = true;
                    self.mode = mode;
                    self.status_message = match mode {
                        TypingMode::InAppTextBox => "در حال گوش دادن (کادر متن)...".into(),
                        TypingMode::DirectGlobal => "در حال گوش دادن (تایپ مستقیم جهانی)...".into(),
                    };
                }
                AsrEvent::PartialText { open, tail } => {
                    self.partial_open = open;
                    self.partial_tail = tail;
                }
                AsrEvent::CommitText(sentence) => {
                    self.partial_open.clear();
                    self.partial_tail.clear();
                    if !self.committed_text.is_empty()
                        && !self.committed_text.ends_with(' ')
                        && !self.committed_text.ends_with('\n')
                    {
                        self.committed_text.push(' ');
                    }
                    self.committed_text.push_str(&sentence);
                }
                AsrEvent::ReplaceAll(full) => {
                    self.partial_open.clear();
                    self.partial_tail.clear();
                    self.committed_text = full;
                }
                AsrEvent::AudioLevel(lvl) => self.audio_level = lvl,
                AsrEvent::SilenceCountdown { elapsed_secs, .. } => {
                    self.silence_elapsed = elapsed_secs;
                }
                AsrEvent::SessionEnded { reason } => {
                    self.is_recording = false;
                    self.worker = None;
                    self.audio_level = 0.0;
                    self.partial_open.clear();
                    self.partial_tail.clear();
                    self.status_message = reason;
                }
                AsrEvent::Error(e) => {
                    self.error_message = Some(e);
                    self.is_recording = false;
                    self.worker = None;
                    self.audio_level = 0.0;
                }
            }
        }

        // رویداد کلید میانبر سراسری (پیش‌فرض F9) -> تغییر وضعیت حالت تایپ مستقیم جهانی
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state == HotKeyState::Pressed && Some(ev.id) == self.hotkey_id {
                self.toggle_recording(TypingMode::DirectGlobal);
            }
        }
    }
}

impl eframe::App for TinyAsrApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();

        if self.config.always_on_top {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::Normal,
            ));
        }

        // درخواست بازترسیم پیوسته حین ضبط یا دانلود
        if self.is_recording || self.is_downloading {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }

        egui::TopBottomPanel::top("header_panel").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.heading(shape_rtl("دستیار تایپ صوتی فارسی (TinyASR)"));
                    ui.separator();
                    let settings_label = if self.show_settings {
                        "بستن تنظیمات"
                    } else {
                        "تنظیمات"
                    };
                    if ui.button(shape_rtl(settings_label)).clicked() {
                        self.show_settings = !self.show_settings;
                    }
                });
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            // نوار وضعیت مدل
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(shape_rtl(&self.model_status));
                        if self.model_paths.is_none() && !self.is_downloading {
                            if ui.button(shape_rtl("تلاش مجدد / دانلود مدل‌ها")).clicked() {
                                self.check_or_download_models(true);
                            }
                        }
                    });
                });
                if let Some(frac) = self.download_progress {
                    ui.add(egui::ProgressBar::new(frac).show_percentage());
                }
            });

            if let Some(err) = self.error_message.clone() {
                ui.add_space(4.0);
                ui.colored_label(egui::Color32::from_rgb(220, 60, 60), shape_rtl(&err));
            }

            ui.add_space(8.0);

            // پنل تنظیمات (در صورت باز بودن)
            if self.show_settings {
                self.render_settings(ui);
                ui.add_space(8.0);
            }

            // انتخاب حالت تایپ
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(shape_rtl("حالت تایپ:"));
                    ui.selectable_value(
                        &mut self.mode,
                        TypingMode::InAppTextBox,
                        shape_rtl("کادر متن درون‌برنامه‌ای"),
                    );
                    ui.selectable_value(
                        &mut self.mode,
                        TypingMode::DirectGlobal,
                        shape_rtl(&format!(
                            "تایپ مستقیم جهانی (میانبر: {})",
                            self.config.hotkey
                        )),
                    );
                });
            });

            ui.add_space(8.0);

            // دکمه واحد شروع/توقف ضبط + نوار سطح صدا + شمارش معکوس سکوت 15 ثانیه‌ای
            ui.horizontal(|ui| {
                let btn_text = if self.is_recording {
                    "توقف ضبط"
                } else {
                    "شروع ضبط"
                };
                let btn_color = if self.is_recording {
                    egui::Color32::from_rgb(200, 45, 45)
                } else {
                    egui::Color32::from_rgb(35, 130, 75)
                };
                let start_stop = egui::Button::new(
                    egui::RichText::new(shape_rtl(btn_text))
                        .size(16.0)
                        .color(egui::Color32::WHITE),
                )
                .fill(btn_color)
                .min_size(egui::vec2(140.0, 40.0));

                if ui
                    .add_enabled(self.model_paths.is_some(), start_stop)
                    .clicked()
                {
                    self.toggle_recording(self.mode);
                }

                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(shape_rtl(&self.status_message));
                    ui.add(
                        egui::ProgressBar::new(self.audio_level)
                            .desired_width(240.0)
                            .text(shape_rtl("سطح میکروفون")),
                    );
                    if self.is_recording {
                        let remain = (self.config.silence_timeout_secs as f32 - self.silence_elapsed)
                            .max(0.0);
                        ui.label(shape_rtl(&format!(
                            "توقف خودکار در سکوت: {:.1} ثانیه باقی‌مانده",
                            remain
                        )));
                    }
                });
            });

            ui.add_space(10.0);

            // پیش‌نمایش زنده (گذر اول استریم + بازکدگذاری موقت)
            let partial = self.combined_partial();
            if !partial.is_empty() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        ui.label(
                            egui::RichText::new(shape_rtl("در حال تشخیص (گذر اول):"))
                                .color(egui::Color32::from_rgb(100, 150, 220))
                                .small(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        ui.label(egui::RichText::new(shape_rtl(&partial)).size(15.0));
                    });
                });
                ui.add_space(6.0);
            }

            // کادر متن نهایی درون‌برنامه‌ای
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(shape_rtl("متن نهایی (پس از گذر دوم):"));
                    if ui.button(shape_rtl("کپی متن")).clicked() {
                        self.copy_text();
                    }
                    if ui.button(shape_rtl("پاک کردن")).clicked() {
                        self.committed_text.clear();
                        self.partial_open.clear();
                        self.partial_tail.clear();
                        self.copy_feedback = None;
                    }
                    if let Some(msg) = &self.copy_feedback {
                        ui.colored_label(
                            egui::Color32::from_rgb(40, 160, 80),
                            shape_rtl(msg),
                        );
                    }
                });
            });

            ui.add_space(4.0);

            let display_height = (ui.available_height() - 16.0).max(160.0);
            // نمایش زیبا و متصل فارسی به‌صورت RTL
            egui::Frame::group(ui.style()).show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(display_height * 0.55)
                    .show(ui, |ui| {
                        let shown = if self.committed_text.is_empty() {
                            "هنوز متنی ثبت نشده است. برای شروع روی «شروع ضبط» کلیک کنید یا کلید میانبر را بزنید."
                        } else {
                            self.committed_text.as_str()
                        };
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            ui.label(egui::RichText::new(shape_rtl(shown)).size(16.0));
                        });
                    });
            });

            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(shape_rtl("کادر ویرایش متن خام (برای اصلاح دستی یا انتخاب با ماوس):"))
                    .small(),
            );
            egui::ScrollArea::vertical()
                .max_height((display_height * 0.4).max(70.0))
                .show(ui, |ui| {
                    ui.add_sized(
                        [ui.available_width(), 64.0],
                        egui::TextEdit::multiline(&mut self.committed_text)
                            .desired_rows(3)
                            .hint_text("Raw UTF-8 text..."),
                    );
                });
        });
    }
}

impl TinyAsrApp {
    fn render_settings(&mut self, ui: &mut egui::Ui) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                ui.strong(shape_rtl("تنظیمات برنامه"));
            });
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(shape_rtl("کلید میانبر تایپ مستقیم:"));
                    egui::ComboBox::from_id_salt("hotkey_preset")
                        .selected_text(&self.hotkey_input)
                        .show_ui(ui, |ui| {
                            for &preset in hotkey::PRESET_HOTKEYS {
                                if ui
                                    .selectable_value(
                                        &mut self.hotkey_input,
                                        preset.to_string(),
                                        preset,
                                    )
                                    .clicked()
                                {
                                    // انتخاب شد؛ با دکمه اعمال ذخیره می‌شود
                                }
                            }
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut self.hotkey_input).desired_width(110.0),
                    );
                    if ui.button(shape_rtl("اعمال و ذخیره")).clicked() {
                        self.apply_hotkey();
                    }
                });
            });

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(shape_rtl("زبان مدل en-fa:"));
                    if ui
                        .selectable_value(&mut self.config.language, "fa".into(), shape_rtl("فارسی (fa)"))
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .selectable_value(&mut self.config.language, "en".into(), shape_rtl("انگلیسی (en)"))
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                });
            });

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(shape_rtl("تایم‌اوت سکوت (ثانیه):"));
                    if ui
                        .add(egui::Slider::new(&mut self.config.silence_timeout_secs, 5..=60))
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                });
            });

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(shape_rtl("روش تایپ مستقیم در ویندوز:"));
                    if ui
                        .selectable_value(
                            &mut self.config.direct_typing_method,
                            DirectTypingMethod::ClipboardPaste,
                            shape_rtl("کلیپ‌بورد Ctrl+V (بهترین برای فارسی)"),
                        )
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .selectable_value(
                            &mut self.config.direct_typing_method,
                            DirectTypingMethod::UnicodeSendInput,
                            shape_rtl("SendInput یونیکد"),
                        )
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                });
            });

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .checkbox(
                            &mut self.config.direct_live_replace,
                            shape_rtl("جایگزینی زنده کلمات موقت با Backspace در تایپ مستقیم"),
                        )
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .checkbox(
                            &mut self.config.always_on_top,
                            shape_rtl("همیشه روی سایر پنجره‌ها"),
                        )
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                });
            });

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(shape_rtl("تعداد هسته‌های CPU:"));
                    if ui
                        .add(egui::Slider::new(&mut self.config.threads, 1..=16))
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                });
            });
        });
    }
}
