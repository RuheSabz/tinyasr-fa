# دستیار تایپ صوتی فارسی (Windows / Rust + Telegram TinyASR)

برنامه دسکتاپ بومی ویندوز نوشته‌شده با **Rust** برای تبدیل گفتار فارسی و انگلیسی (Code-Switching) به متن با استفاده از موتور متن‌باز **TinyASR** تلگرام (`dkaraush/tinyasr`).

## امکانات کلیدی

- **کاملاً آفلاین و سبک**: استفاده از مدل فشرده **`en-fa.tzf.gz`** (حدود 30.1 مگابایت، معماری Zipformer INT4) و **`silero_vad.onnx.gz`** (1.94 مگابایت) بدون نیاز به کارت گرافیک (GPU).
- **دو حالت تایپ**:
  - **کادر متن درون‌برنامه‌ای**: نمایش متن با دکمه **کپی متن** و یک **دکمه واحد شروع/توقف ضبط**.
  - **تایپ مستقیم جهانی**: نوشتن مستقیم درون برنامه فعال ویندوز (Word، تلگرام، مرورگر و ...) با **کلید میانبر `F9`** (از طریق `SendInput` یونیکد یا جایگزین ایمن کلیپ‌بورد `Ctrl+V` برای نمایش صحیح حروف متصل فارسی/انگلیسی).
- **کلید میانبر قابل تنظیم**: پیش‌فرض `F9`؛ قابل تغییر در بخش تنظیمات و ذخیره خودکار در `config.json`.
- **استریم زنده + بررسی گذر دوم**: نمایش آنی متن حین صحبت (`Event::Partial`) و بازکدگذاری دقیق‌تر با کانتکست کامل پس از مکث یا پایان جمله (`Event::Commit` / `session.finish()`).
- **توقف خودکار پس از سکوت**: تا **15 ثانیه** سکوت منتظر ادامه صحبت می‌ماند و سپس جلسه ضبط را به‌طور خودکار می‌بندد (قابل تغییر در تنظیمات).
- **رابط کاربری فارسی**: همراه با موتور داخلی شکل‌دهی حروف فارسی و جهت‌دهی راست‌به‌چپ (RTL/BiDi) در `egui`.

## روش ۱: ساخت فایل اجرایی روی GitHub (بدون نصب هیچ ابزار محلی)

1. در GitHub یک مخزن (Repository) جدید بسازید (عمومی یا خصوصی).
2. فایل‌های استخراج‌شده پروژه را در ریشه مخزن آپلود کنید و مطمئن شوید پوشه پنهان **`.github/workflows/build-windows.yml`** حتماً آپلود شده است.
3. وارد تب **Actions** مخزن شوید.
4. اگر ساخت خودکار شروع نشده بود، روی **Build Windows Executable (TinyASR FA)** کلیک کرده و دکمه **Run workflow** را بزنید.
5. تا نمایش تیک سبز صبر کنید، سپس از بخش **Artifacts** فایل **`tinyasr-fa-windows-exe`** را دانلود و استخراج کنید (شامل `tinyasr-fa.exe`، `setup_models.ps1`، `README.md` و مدل‌ها).

## روش ۲: کامپایل دستی روی ویندوز

### پیش‌نیازها
1. نصب **Rust 1.85 یا بالاتر** (به دلیل `edition = "2024"` در مخزن `dkaraush/tinyasr`) از [rustup.rs](https://rustup.rs/).
2. نصب **Visual Studio Build Tools** با گزینه **Desktop development with C++**.
3. نصب **Git**.

### دانلود مدل‌ها
- **خودکار در اولین اجرا**: کافی است برنامه را اجرا کنید؛ در صورت نبودن مدل‌ها، فایل‌های `en-fa.tzf.gz` و `silero_vad.onnx.gz` به‌صورت خودکار دانلود و استخراج می‌شوند.
- **اسکریپت PowerShell**:
```powershell
powershell -ExecutionPolicy Bypass -File .\setup_models.ps1
```
یا فایل‌های مدل را از [مخزن TinyASR در HuggingFace](https://huggingface.co/TelegramMessenger/TinyASR/tree/main/models) دانلود کرده و در پوشه `models\` کنار فایل اجرایی قرار دهید.

### بیلد و اجرا
```powershell
cargo build --release
.\target\release\tinyasr-fa.exe
```

## ساختار پروژه

- `.github/workflows/build-windows.yml` — پایپ‌لاین GitHub Actions برای کامپایل خودکار روی `windows-latest`.
- `Cargo.toml` — تعریف وابستگی‌ها (شامل `tinyasr` مستقیم از GitHub).
- `src/main.rs` — رابط کاربری فارسی با `eframe` / `egui`.
- `src/persian_bidi.rs` — اتصال حروف فارسی و چینش راست‌به‌چپ در `egui`.
- `src/asr_worker.rs` — اجرای `tinyasr::Models` و `tinyasr::Session`، استریم زنده، گذر دوم و تایم‌اوت 15 ثانیه‌ای سکوت.
- `src/audio.rs` — ضبط میکروفون با `cpal` و تبدیل به مونو 16kHz float32.
- `src/input_sim.rs` — تایپ مستقیم در ویندوز با `SendInput` (`KEYEVENTF_UNICODE`) و جایگزین کلیپ‌بورد.
- `src/hotkey.rs` — ثبت و تغییر کلید میانبر سراسری (پیش‌فرض `F9`).
- `src/models.rs` — یافتن، دانلود و استخراج مدل‌های `.tzf.gz` و `.onnx.gz`.
- `src/config.rs` — ذخیره و بازیابی تنظیمات در `config.json`.
- `setup_models.ps1` — اسکریپت آماده دانلود و استخراج مدل‌ها در PowerShell.
