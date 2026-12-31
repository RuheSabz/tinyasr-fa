//! ماژول بازتولید شکل حروف فارسی و چینش راست‌به‌چپ (RTL/BiDi) برای نمایش صحیح در egui
//! کتابخانه egui به‌صورت پیش‌فرض اتصال حروف فارسی/عربی را انجام نمی‌دهد.

/// بررسی آیا کاراکتر در بازه فارسی/عربی است
fn is_arabic_letter(ch: char) -> bool {
    matches!(
        ch,
        '\u{0621}'..='\u{064A}'
            | '\u{067E}' // پ
            | '\u{0686}' // چ
            | '\u{0698}' // ژ
            | '\u{06A9}' // ک
            | '\u{06AF}' // گ
            | '\u{06CC}' // ی
            | '\u{0640}' // ـ
    )
}

/// نگاشت شکل‌های نمایشی (Isolated, Final, Initial, Medial) در Arabic Presentation Forms-B / A
fn forms(ch: char) -> Option<(char, Option<char>, Option<char>, Option<char>)> {
    Some(match ch {
        'آ' => ('\u{FE81}', Some('\u{FE82}'), None, None),
        'أ' => ('\u{FE83}', Some('\u{FE84}'), None, None),
        'ؤ' => ('\u{FE85}', Some('\u{FE86}'), None, None),
        'إ' => ('\u{FE87}', Some('\u{FE88}'), None, None),
        'ئ' => ('\u{FE89}', Some('\u{FE8A}'), Some('\u{FE8B}'), Some('\u{FE8C}')),
        'ا' => ('\u{FE8D}', Some('\u{FE8E}'), None, None),
        'ب' => ('\u{FE8F}', Some('\u{FE90}'), Some('\u{FE91}'), Some('\u{FE92}')),
        'ة' => ('\u{FE93}', Some('\u{FE94}'), None, None),
        'ت' => ('\u{FE95}', Some('\u{FE96}'), Some('\u{FE97}'), Some('\u{FE98}')),
        'ث' => ('\u{FE99}', Some('\u{FE9A}'), Some('\u{FE9B}'), Some('\u{FE9C}')),
        'ج' => ('\u{FE9D}', Some('\u{FE9E}'), Some('\u{FE9F}'), Some('\u{FEA0}')),
        'چ' => ('\u{FB7A}', Some('\u{FB7B}'), Some('\u{FB7C}'), Some('\u{FB7D}')),
        'ح' => ('\u{FEA1}', Some('\u{FEA2}'), Some('\u{FEA3}'), Some('\u{FEA4}')),
        'خ' => ('\u{FEA5}', Some('\u{FEA6}'), Some('\u{FEA7}'), Some('\u{FEA8}')),
        'د' => ('\u{FEA9}', Some('\u{FEAA}'), None, None),
        'ذ' => ('\u{FEAB}', Some('\u{FEAC}'), None, None),
        'ر' => ('\u{FEAD}', Some('\u{FEAE}'), None, None),
        'ز' => ('\u{FEAF}', Some('\u{FEB0}'), None, None),
        'ژ' => ('\u{FB8A}', Some('\u{FB8B}'), None, None),
        'س' => ('\u{FEB1}', Some('\u{FEB2}'), Some('\u{FEB3}'), Some('\u{FEB4}')),
        'ش' => ('\u{FEB5}', Some('\u{FEB6}'), Some('\u{FEB7}'), Some('\u{FEB8}')),
        'ص' => ('\u{FEB9}', Some('\u{FEBA}'), Some('\u{FEBB}'), Some('\u{FEBC}')),
        'ض' => ('\u{FEBD}', Some('\u{FEBE}'), Some('\u{FEBF}'), Some('\u{FEC0}')),
        'ط' => ('\u{FEC1}', Some('\u{FEC2}'), Some('\u{FEC3}'), Some('\u{FEC4}')),
        'ظ' => ('\u{FEC5}', Some('\u{FEC6}'), Some('\u{FEC7}'), Some('\u{FEC8}')),
        'ع' => ('\u{FEC9}', Some('\u{FECA}'), Some('\u{FECB}'), Some('\u{FECC}')),
        'غ' => ('\u{FECD}', Some('\u{FECE}'), Some('\u{FECF}'), Some('\u{FED0}')),
        'ف' => ('\u{FED1}', Some('\u{FED2}'), Some('\u{FED3}'), Some('\u{FED4}')),
        'ق' => ('\u{FED5}', Some('\u{FED6}'), Some('\u{FED7}'), Some('\u{FED8}')),
        'ک' | 'ك' => ('\u{FB8E}', Some('\u{FB8F}'), Some('\u{FB90}'), Some('\u{FB91}')),
        'گ' => ('\u{FB92}', Some('\u{FB93}'), Some('\u{FB94}'), Some('\u{FB95}')),
        'ل' => ('\u{FEDD}', Some('\u{FEDE}'), Some('\u{FEDF}'), Some('\u{FEE0}')),
        'م' => ('\u{FEE1}', Some('\u{FEE2}'), Some('\u{FEE3}'), Some('\u{FEE4}')),
        'ن' => ('\u{FEE5}', Some('\u{FEE6}'), Some('\u{FEE7}'), Some('\u{FEE8}')),
        'و' => ('\u{FEED}', Some('\u{FEEE}'), None, None),
        'ه' => ('\u{FEE9}', Some('\u{FEEA}'), Some('\u{FEEB}'), Some('\u{FEEC}')),
        'ی' | 'ي' => ('\u{FBFC}', Some('\u{FBFD}'), Some('\u{FBFE}'), Some('\u{FBFF}')),
        'ى' => ('\u{FEEF}', Some('\u{FEF0}'), Some('\u{FBFE}'), Some('\u{FBFF}')),
        'ء' => ('\u{FE80}', None, None, None),
        'ـ' => ('\u{0640}', Some('\u{0640}'), Some('\u{0640}'), Some('\u{0640}')),
        _ => return None,
    })
}

fn connects_prev(ch: char) -> bool {
    forms(ch).map(|f| f.1.is_some()).unwrap_or(false)
}

fn connects_next(ch: char) -> bool {
    forms(ch).map(|f| f.2.is_some()).unwrap_or(false)
}

/// تبدیل یک رشته فارسی/انگلیسی به نمایش دیداری متصل و راست‌به‌چپ برای egui
/// (متن اصلی برای کپی و تایپ مستقیم دست‌نخورده باقی می‌ماند.)
pub fn shape_rtl(input: &str) -> String {
    input
        .lines()
        .map(shape_rtl_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn shape_rtl_line(line: &str) -> String {
    if !line.chars().any(is_arabic_letter) {
        return line.to_string();
    }

    let chars: Vec<char> = line.chars().collect();
    let mut shaped: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        let prev_connects = i > 0 && connects_next(chars[i - 1]);

        // لیگچر «لا»
        if ch == 'ل' && i + 1 < chars.len() {
            let lam_alef = match chars[i + 1] {
                'ا' => Some(if prev_connects { '\u{FEFC}' } else { '\u{FEFB}' }),
                'آ' => Some(if prev_connects { '\u{FEF6}' } else { '\u{FEF5}' }),
                'أ' => Some(if prev_connects { '\u{FEF8}' } else { '\u{FEF7}' }),
                'إ' => Some(if prev_connects { '\u{FEFA}' } else { '\u{FEF9}' }),
                _ => None,
            };
            if let Some(lig) = lam_alef {
                shaped.push(lig);
                i += 2;
                continue;
            }
        }

        if let Some((iso, fin, ini, med)) = forms(ch) {
            let next_connects = i + 1 < chars.len() && connects_prev(chars[i + 1]);
            let use_prev = prev_connects && fin.is_some();
            let use_next = next_connects && ini.is_some();
            let out_ch = match (use_prev, use_next) {
                (true, true) => med.unwrap_or(iso),
                (true, false) => fin.unwrap_or(iso),
                (false, true) => ini.unwrap_or(iso),
                (false, false) => iso,
            };
            shaped.push(out_ch);
        } else {
            // برگرداندن پرانتزها در جهت RTL
            let mirrored = match ch {
                '(' => ')',
                ')' => '(',
                '[' => ']',
                ']' => '[',
                '{' => '}',
                '}' => '{',
                _ => ch,
            };
            shaped.push(mirrored);
        }
        i += 1;
    }

    // حفظ ترتیب چپ‌به‌راست برای بخش‌های لاتین و اعداد، و معکوس‌سازی بخش‌های فارسی
    let mut runs: Vec<(bool, Vec<char>)> = Vec::new();
    for ch in shaped {
        let is_ltr = ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '/' | ':' | '-' | '+' | '@' | '#');
        if let Some((last_ltr, buf)) = runs.last_mut() {
            if *last_ltr == is_ltr {
                buf.push(ch);
                continue;
            }
        }
        runs.push((is_ltr, vec![ch]));
    }

    let mut out = String::with_capacity(line.len() + 8);
    for (is_ltr, buf) in runs.into_iter().rev() {
        if is_ltr {
            for c in buf {
                out.push(c);
            }
        } else {
            for c in buf.into_iter().rev() {
                out.push(c);
            }
        }
    }
    out
}
