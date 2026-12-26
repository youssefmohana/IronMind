//! Arabic text: letters take the shape that joins them to their neighbours, and
//! lines are put in the order they are seen, right to left where Arabic is.
//!
//! Text is kept in the order it is typed ("logical"). Only drawing changes it:
//! `display` gives the characters to draw from left to right.
//!
//! shortcut: a simplified Unicode bidirectional algorithm (no explicit embeddings,
//! brackets only mirrored, not paired), enough for Arabic with English words and
//! numbers in it; upgrade to the full UBA if mixed nesting shows up wrong.

use alloc::string::String;
use alloc::vec::Vec;

/// How a letter joins: `None` for marks and non-Arabic characters.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Join {
    /// Joins nothing (hamza).
    Alone,
    /// Joins only the letter before it (alef, dal, reh, waw...).
    Right,
    /// Joins on both sides (beh, seen, lam, meem...).
    Both,
    /// Tatweel: stretches, joins both sides, has no shapes.
    Causing,
}

/// The first presentation form (isolated) of 0621..=064A, and how it joins.
fn letter(c: char) -> Option<(u32, Join)> {
    use Join::*;
    // Forms per letter in order: 1 for Alone, 2 for Right, 4 for Both.
    const KINDS: [Join; 42] = [
        Alone, Right, Right, Right, Right, Both, Right, Both, Right, Both, Both, Both, Both, Both, Right, Right, Right,
        Right, Both, Both, Both, Both, Both, Both, Both, Both, // 0621..=063A
        Alone, Alone, Alone, Alone, Alone, Causing, // 063B..=0640: unused, tatweel
        Both, Both, Both, Both, Both, Both, Both, Right, Right, Both, // 0641..=064A
    ];
    let i = (c as u32).checked_sub(0x621).filter(|&i| i < 42)? as usize;
    if (0x63B..=0x63F).contains(&(c as u32)) {
        return None;
    }
    if c == '\u{640}' {
        return Some((0, Causing));
    }
    let mut base = 0xFE80;
    for (k, kind) in KINDS.iter().enumerate().take(i) {
        if !(0x1A..=0x1F).contains(&k) {
            base += match kind {
                Alone => 1,
                Right => 2,
                _ => 4,
            };
        }
    }
    Some((base, KINDS[i]))
}

fn is_mark(c: char) -> bool {
    ('\u{64B}'..='\u{652}').contains(&c) || c == '\u{670}'
}

/// Whether the text has anything that needs shaping or right-to-left order.
pub fn has_arabic(s: &str) -> bool {
    s.chars().any(is_rtl)
}

fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x600..=0x6FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Letters in their joined shapes. With `ligatures`, lam then alef becomes one
/// character (the text gets shorter); without, every character keeps its place,
/// as a terminal's grid needs.
pub fn shape(text: &[char], ligatures: bool) -> Vec<char> {
    // The neighbouring letter that is not a mark.
    let near = |from: usize, back: bool| -> Option<char> {
        let mut i = from;
        loop {
            i = if back { i.checked_sub(1)? } else { i + 1 };
            let c = *text.get(i)?;
            if !is_mark(c) {
                return Some(c);
            }
        }
    };
    let joins_next = |c: Option<char>| c.and_then(letter).is_some_and(|(_, j)| matches!(j, Join::Both | Join::Causing));
    let joins_prev = |c: Option<char>| c.and_then(letter).is_some_and(|(_, j)| j != Join::Alone);
    let mut out = Vec::with_capacity(text.len());
    let mut skip = None;
    for (i, &c) in text.iter().enumerate() {
        if skip == Some(i) {
            continue;
        }
        let Some((base, join)) = letter(c) else {
            out.push(c);
            continue;
        };
        let before = joins_next(near(i, true)) && join != Join::Alone;
        let next = near(i, false);
        if ligatures && c == '\u{644}' {
            let alef = ['\u{622}', '\u{623}', '\u{625}', '\u{627}'].iter().position(|&a| Some(a) == next);
            if let Some(k) = alef {
                let at = (i + 1..text.len()).find(|&j| !is_mark(text[j]));
                skip = at;
                out.push(char::from_u32(0xFEF5 + 2 * k as u32 + before as u32).unwrap_or(c));
                continue;
            }
        }
        let after = matches!(join, Join::Both | Join::Causing) && joins_prev(next);
        let form = match (join, before, after) {
            (Join::Causing, ..) | (Join::Alone, ..) => 0,
            (_, false, false) => 0,
            (_, true, false) => 1,
            (_, false, true) => 2,
            (_, true, true) => 3,
        };
        out.push(if join == Join::Causing { c } else { char::from_u32(base + form).unwrap_or(c) });
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Left,
    Right,
    Number,
    Neutral,
}

fn class(c: char) -> Class {
    if c.is_ascii_digit() || ('\u{660}'..='\u{669}').contains(&c) || ('\u{6F0}'..='\u{6F9}').contains(&c) {
        Class::Number
    } else if is_rtl(c) {
        Class::Right
    } else if c.is_alphabetic() {
        Class::Left
    } else {
        Class::Neutral
    }
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

/// Where each character goes: for every place from the left, the index of the
/// character drawn there, and whether it is mirrored. A vowel mark stays right
/// after its letter, so it is drawn over it.
pub fn order(text: &[char]) -> Vec<(usize, bool)> {
    let classes: Vec<Class> = text.iter().map(|&c| class(c)).collect();
    let rtl = classes.iter().find(|c| matches!(c, Class::Left | Class::Right)) == Some(&Class::Right);
    let base = rtl as u8;
    // Numbers keep their own order inside Arabic: two levels up in either case.
    let mut levels: Vec<u8> = classes
        .iter()
        .map(|c| match c {
            Class::Left => if rtl { 2 } else { 0 },
            Class::Right => 1,
            Class::Number => if rtl { 2 } else { 0 },
            Class::Neutral => base,
        })
        .collect();
    // A number after Arabic in an English line still reads inside the Arabic.
    let mut last_strong = if rtl { Class::Right } else { Class::Left };
    for (i, c) in classes.iter().enumerate() {
        match c {
            Class::Left | Class::Right => last_strong = *c,
            Class::Number if last_strong == Class::Right => levels[i] = 2,
            _ => {}
        }
    }
    // Spaces and punctuation between two runs of the same direction join them.
    let strong_at: Vec<Option<bool>> = (0..text.len())
        .map(|i| match classes[i] {
            Class::Left => Some(false),
            Class::Right => Some(true),
            Class::Number => Some(levels[i] == 2 && last_right_before(&classes, i)),
            Class::Neutral => None,
        })
        .collect();
    let strong = |i: usize| strong_at[i];
    let mut i = 0;
    while i < text.len() {
        if classes[i] != Class::Neutral || is_mark(text[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < text.len() && classes[i] == Class::Neutral && !is_mark(text[i]) {
            i += 1;
        }
        let before = start.checked_sub(1).and_then(strong).unwrap_or(rtl);
        let after = (i < text.len()).then(|| strong(i)).flatten().unwrap_or(rtl);
        if before == after {
            // Arabic is level 1; English inside an Arabic line is level 2.
            levels[start..i].fill(if before { 1 } else if rtl { 2 } else { 0 });
        }
    }
    // Marks take their letter's level.
    for i in 1..text.len() {
        if is_mark(text[i]) {
            levels[i] = levels[i - 1];
        }
    }
    // Clusters: a letter and the marks after it move together.
    let mut clusters: Vec<(usize, usize, u8)> = Vec::new();
    for i in 0..text.len() {
        match clusters.last_mut() {
            Some(last) if is_mark(text[i]) => last.1 = i + 1,
            _ => clusters.push((i, i + 1, levels[i])),
        }
    }
    let top = clusters.iter().map(|c| c.2).max().unwrap_or(0);
    for level in (1..=top).rev() {
        let mut k = 0;
        while k < clusters.len() {
            if clusters[k].2 < level {
                k += 1;
                continue;
            }
            let start = k;
            while k < clusters.len() && clusters[k].2 >= level {
                k += 1;
            }
            clusters[start..k].reverse();
        }
    }
    clusters.iter().flat_map(|&(a, b, level)| (a..b).map(move |i| (i, level % 2 == 1))).collect()
}

fn last_right_before(classes: &[Class], i: usize) -> bool {
    classes[..i].iter().rev().find(|c| matches!(c, Class::Left | Class::Right)) == Some(&Class::Right)
}

/// The characters of a line as they are drawn, from left to right.
pub fn display(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let shaped = shape(&chars, true);
    order(&shaped).into_iter().map(|(i, m)| if m { mirror(shaped[i]) } else { shaped[i] }).collect()
}

/// Like `display`, keeping one character per place, for a grid of cells:
/// the shaped characters, and for each place from the left, the index drawn there.
pub fn display_cells(chars: &[char]) -> (Vec<char>, Vec<usize>) {
    let shaped = shape(chars, false);
    let order = order(&shaped);
    let drawn = order.iter().map(|&(i, m)| if m { mirror(shaped[i]) } else { shaped[i] }).collect();
    (drawn, order.into_iter().map(|(i, _)| i).collect())
}

#[cfg(not(test))]
static ARABIC: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
// Tests run side by side: each keeps its own language.
#[cfg(test)]
std::thread_local!(static ARABIC: core::cell::Cell<bool> = const { core::cell::Cell::new(false) });

/// Whether the interface speaks Arabic.
pub fn on() -> bool {
    #[cfg(not(test))]
    return ARABIC.load(core::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    ARABIC.with(|a| a.get())
}

pub fn set(on: bool) {
    #[cfg(not(test))]
    ARABIC.store(on, core::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    ARABIC.with(|a| a.set(on))
}

/// Interface text in the chosen language. Text without a translation stays English.
pub fn tr(en: &str) -> &str {
    if !on() {
        return en;
    }
    match en {
        "Terminal" => "الطرفية",
        "Chat" => "المحادثة",
        "Files" => "الملفات",
        "Editor" => "المحرر",
        "Monitor" => "المراقب",
        "Neural Lab" => "مختبر الشبكات",
        "Benchmark" => "قياس الأداء",
        "Music" => "الموسيقى",
        "Calculator" => "الحاسبة",
        "Clock" => "الساعة",
        "System" => "النظام",
        "Search apps, or type a command to run" => "ابحث عن تطبيق، أو اكتب أمرًا لتشغيله",
        "Shut down" => "إيقاف التشغيل",
        "Job" => "المهمة",
        "finished" => "انتهت",
        "failed" => "فشلت",
        "was stopped" => "أُوقفت",
        "Good morning" => "صباح الخير",
        "Good afternoon" => "نهارك سعيد",
        "Good evening" => "مساء الخير",
        "All systems online" => "كل الأنظمة تعمل",
        "Restart" => "إعادة التشغيل",
        "\u{b7} its own kernel, in Rust" => "\u{b7} نواة خاصة بلغة Rust",
        "Team" => "الفريق",
        "agent" => "وكيل",
        "agents" => "وكلاء",
        "job" => "مهمة",
        "jobs" => "مهام",
        "Language" => "اللغة",
        "Save" => "حفظ",
        "Revert" => "تراجع",
        "New file" => "ملف جديد",
        "New folder" => "مجلد جديد",
        "Delete" => "حذف",
        "Rename" => "إعادة تسمية",
        "Undo" => "تراجع",
        "Up" => "أعلى",
        "free" => "متاحة",
        "This folder is empty." => "هذا المجلد فارغ.",
        "Name of the new file: " => "اسم الملف الجديد: ",
        "Name of the new folder: " => "اسم المجلد الجديد: ",
        "New name: " => "الاسم الجديد: ",
        "Enter open   Del delete   Ctrl+R rename   Ctrl+Z undo" => "Enter فتح   Del حذف   Ctrl+R تسمية   Ctrl+Z تراجع",
        "Open: " => "فتح: ",
        "No file has that in its path" => "لا يوجد ملف بهذا في مساره",
        "Put the cursor at the end of the line first" => "ضع المؤشر في آخر السطر أولًا",
        "The model reads it, Escape stops" => "النموذج يقرأ، Escape للإيقاف",
        "The model reads it" => "النموذج يقرأ",
        "Tab takes it, any other key drops it" => "Tab لقبوله، وأي مفتاح آخر لرفضه",
        "These files are in no Git project" => "هذه الملفات ليست في مشروع Git",
        "A accept, Space leave out, X discard, C commit, ? notes" => "A قبول، مسافة استبعاد، X تجاهل، C إيداع، ? ملاحظات",
        "Commit" => "إيداع",
        "Notes" => "ملاحظات",
        "Send" => "إرسال",
        "Stop" => "إيقاف",
        "Start" => "ابدأ",
        "Reset" => "إعادة",
        "Stopwatch" => "ساعة الإيقاف",
        "Train network" => "درّب الشبكة",
        "Test saved" => "اختبر المحفوظة",
        "Unload" => "إلغاء التحميل",
        "New chat" => "محادثة جديدة",
        "Load" => "تحميل",
        "Run benchmark" => "شغّل القياس",
        "Running..." => "يعمل...",
        "Apps" => "التطبيقات",
        "Builds" => "البناء",
        "Installed" => "المثبّت",
        "What apps were allowed and did" => "ما سُمح للتطبيقات به وما فعلته",
        "Nothing yet. Each app that runs shows up here." => "لا شيء بعد. يظهر هنا كل تطبيق يعمل.",
        "running" => "يعمل",
        "ended" => "انتهى",
        "OK" => "سليم",
        "BAD" => "فاشل",
        "No project was built yet" => "لم يُبنَ أي مشروع بعد",
        "In a project's folder, type: iron build" => "في مجلد المشروع اكتب: iron build",
        "Enter: first problem   B: build   T: test   W: watch" => "Enter: أول مشكلة   B: بناء   T: اختبار   W: مراقبة",
        "Not now" => "ليس الآن",
        "Allow once" => "اسمح مرة",
        "Always" => "دائمًا",
        "may this app do that?" => "هل تسمح لهذا التطبيق بذلك؟",
        "Its author gives no reason." => "لا يذكر مؤلفه سببًا.",
        "Its author says:" => "يقول مؤلفه:",
        "It wants to" => "يريد أن",
        _ => en,
    }
}

/// Eastern Arabic digits, as written in Egypt: 2026 becomes ٢٠٢٦.
pub fn digits(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_digit() { char::from_u32(0x660 + c as u32 - '0' as u32).unwrap_or(c) } else { c }).collect()
}

pub const DAYS: [&str; 7] = ["الأحد", "الاثنين", "الثلاثاء", "الأربعاء", "الخميس", "الجمعة", "السبت"];
/// The month names used in Egypt.
pub const MONTHS: [&str; 12] =
    ["يناير", "فبراير", "مارس", "أبريل", "مايو", "يونيو", "يوليو", "أغسطس", "سبتمبر", "أكتوبر", "نوفمبر", "ديسمبر"];
pub const HIJRI_MONTHS: [&str; 12] = [
    "محرم", "صفر", "ربيع الأول", "ربيع الآخر", "جمادى الأولى", "جمادى الآخرة", "رجب", "شعبان", "رمضان", "شوال",
    "ذو القعدة", "ذو الحجة",
];

/// The Hijri date (year, month 1..=12, day) of a Gregorian date.
/// shortcut: the arithmetic (tabular) calendar, which can be a day off the moon
/// sighting Egypt announces; use announced month starts if that day matters.
pub fn hijri(year: i32, month: u32, day: u32) -> (i32, u32, u32) {
    // Days since 1 January 4713 BC (Julian day number).
    let (y, m) = if month <= 2 { (year - 1, month as i32 + 12) } else { (year, month as i32) };
    let a = y.div_euclid(100);
    let b = 2 - a + a.div_euclid(4);
    let jd = (365.25 * (y + 4716) as f64) as i32 + (30.6001 * (m + 1) as f64) as i32 + day as i32 + b - 1524;
    // Tabular Islamic calendar, epoch 16 July 622 (Julian day 1948440).
    let days = jd - 1948440 + 10632;
    let cycles = (days - 1).div_euclid(10631);
    let days = days - 10631 * cycles + 354;
    let j = ((10985 - days) / 5316) * ((50 * days) / 17719) + (days / 5670) * ((43 * days) / 15238);
    let days = days - ((30 - j) / 15) * ((17719 * j) / 50) - (j / 16) * ((15238 * j) / 43) + 29;
    let hm = (24 * days) / 709;
    let hd = days - (709 * hm) / 24;
    let hy = 30 * cycles + j - 30;
    (hy, hm as u32, hd as u32)
}

/// The character a key gives with the Arabic (101) layout, from the character it
/// gives on a US keyboard. The lam-alef key gives two characters.
pub fn key(us: char) -> &'static str {
    const PLAIN: &str = "`qwertyuiop[]asdfghjkl;'zxcvnm,./";
    const ARABIC: [&str; 33] = [
        "ذ", "ض", "ص", "ث", "ق", "ف", "غ", "ع", "ه", "خ", "ح", "ج", "د", "ش", "س", "ي", "ب", "ل", "ا", "ت", "ن", "م",
        "ك", "ط", "ئ", "ء", "ؤ", "ر", "ى", "ة", "و", "ز", "ظ",
    ];
    const SHIFTED: &str = "QWERTYUIOPASDFGHJKLZXCVBNM?";
    const ARABIC_SHIFTED: [&str; 27] = [
        "\u{64E}", "\u{64B}", "\u{64F}", "\u{64C}", "لإ", "إ", "‘", "÷", "×", "؛", "\u{650}", "\u{64D}", "]", "[",
        "لأ", "أ", "ـ", "،", "/", "~", "\u{652}", "}", "{", "لآ", "آ", "’", "؟",
    ];
    if us == 'b' {
        return "لا";
    }
    if let Some(i) = PLAIN.chars().position(|c| c == us) {
        return ARABIC[i];
    }
    if let Some(i) = SHIFTED.chars().position(|c| c == us) {
        return ARABIC_SHIFTED[i];
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(s: &str) -> Vec<u32> {
        s.chars().map(|c| c as u32).collect()
    }

    #[test]
    fn letters_join() {
        // "سلام": seen initial, lam-alef final ligature, meem isolated.
        let shaped: String = shape(&"سلام".chars().collect::<Vec<_>>(), true).into_iter().collect();
        assert_eq!(codes(&shaped), [0xFEB3, 0xFEFC, 0xFEE1]);
        // Without ligatures, lam is medial and alef final.
        let cells: String = shape(&"سلام".chars().collect::<Vec<_>>(), false).into_iter().collect();
        assert_eq!(codes(&cells), [0xFEB3, 0xFEE0, 0xFE8E, 0xFEE1]);
        // "محمد": meem initial, hah medial, meem medial, dal final.
        let shaped: String = shape(&"محمد".chars().collect::<Vec<_>>(), true).into_iter().collect();
        assert_eq!(codes(&shaped), [0xFEE3, 0xFEA4, 0xFEE4, 0xFEAA]);
        // Waw does not join what comes after it: "ودب" = waw isolated, dal isolated, beh isolated.
        let shaped: String = shape(&"ودب".chars().collect::<Vec<_>>(), true).into_iter().collect();
        assert_eq!(codes(&shaped), [0xFEED, 0xFEA9, 0xFE8F]);
        // Marks do not break a join: "بَب" = beh initial, fatha, beh final.
        let shaped: String = shape(&"بَب".chars().collect::<Vec<_>>(), true).into_iter().collect();
        assert_eq!(codes(&shaped), [0xFE91, 0x64E, 0xFE90]);
        // Every letter maps into presentation forms B.
        for c in (0x621..=0x64A).filter_map(char::from_u32) {
            if let Some((base, _)) = letter(c) {
                assert!(c == '\u{640}' || (0xFE80..=0xFEF4).contains(&base), "{c}");
            }
        }
        assert_eq!(letter('\u{64A}').unwrap().0, 0xFEF1);
    }

    #[test]
    fn lines_read_right_to_left() {
        // Arabic only: reversed.
        assert_eq!(display("ب ت"), "\u{FE95} \u{FE8F}");
        // English stays as it is.
        assert_eq!(display("cargo build"), "cargo build");
        // Arabic line with a number and an English word: they keep their own order.
        let line = display("ب 123 rust ت");
        assert_eq!(line, "\u{FE95} rust 123 \u{FE8F}");
        // English line with an Arabic word: only the word turns around.
        assert_eq!(display("say بت now"), "say \u{FE96}\u{FE91} now");
        // English words between Arabic ones keep their order.
        assert_eq!(display("ب rust code ت"), "\u{FE95} rust code \u{FE8F}");
        // Brackets in Arabic are mirrored.
        assert_eq!(display("ب(ت)"), "(\u{FE95})\u{FE8F}");
        // A mark stays after its letter.
        let cells = display("بَ ت");
        assert_eq!(codes(&cells), [0xFE95, 0x20, 0xFE8F, 0x64E]);
    }

    #[test]
    fn calendar_and_keys() {
        // 1 Ramadan 1447 fell on 18 February 2026 (tabular: 18 February).
        assert_eq!(hijri(2026, 2, 18), (1447, 9, 1));
        assert_eq!(hijri(2026, 12, 19).0, 1448);
        assert_eq!(digits("19:05 2026"), "١٩:٠٥ ٢٠٢٦");
        assert_eq!(key('h'), "ا");
        assert_eq!(key('b'), "لا");
        assert_eq!(key('j'), "ت");
        assert_eq!(key('/'), "ظ");
        assert_eq!(key('?'), "؟");
        assert_eq!(key('1'), "");
    }

    #[test]
    fn words_in_order() {
        // Two words: the first word read is on the right.
        let line: Vec<u32> = display("بب تت").chars().map(|c| c as u32).collect();
        assert_eq!(line, [0xFE96, 0xFE97, 0x20, 0xFE90, 0xFE91]);
    }

    #[test]
    fn cells_keep_their_count() {
        let chars: Vec<char> = "مرحبا world".chars().collect();
        let (drawn, order) = display_cells(&chars);
        assert_eq!(drawn.len(), chars.len());
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(sorted, (0..chars.len()).collect::<Vec<_>>());
    }
}
