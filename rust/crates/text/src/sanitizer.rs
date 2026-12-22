//! Output cleanup and translation validation for the translation pipeline.
//!
//! Port of `windows/deepl_ofm/core/sanitizer.py`, which follows
//! `Sources/HyMT/Support/OutputSanitizer.swift` (leaked chat-template tokens)
//! plus the block validation helpers from
//! `Sources/HyMT/Services/TranslationService.swift` (`validated` /
//! `translateBlock`: empty, repetition, script, role-token, instruction-echo,
//! meta-answer and length checks). Every check mirrors the Swift thresholds and
//! marker lists; [`OutputSanitizer::is_degenerate`] returns the compact set of
//! reasons documented in `CONTRACTS.md`.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::chunker::TextChunker;

/// Leaked Hy-MT chat-template fragments removed before validation.
const KNOWN_LEAKS: [&str; 9] = [
    "<｜hy_place\u{2581}holder\u{2581}no\u{2581}2｜>",
    "<｜hy_place\u{2581}holder\u{2581}no\u{2581}8｜>",
    "<｜hy_end\u{2581}of\u{2581}sentence｜>",
    "｜hy_end\u{2581}of\u{2581}sentence｜",
    "｜hy_end",
    "hy-Assistant",
    "hy-User",
    "hy_Assistant",
    "hy_User",
];

/// A plain "|" starts a table cell ("| hydrogen |"), not a token.
const RE_HY_TOKEN: &str = r"(?:<[|｜]?|｜)hy_[A-Za-z0-9_▁]*[>|]?";
const RE_HY_TAIL: &str = r"(?:<[|｜]?|｜)\s*hy(?:[-_/▁]|end|user|assistant|place)[^>\n]*";
const RE_OPEN_ANGLE: &str = r"<｜[^>]*$";
const RE_OPEN_CLOSE: &str = r"</｜[^>]*$";
/// Python's `$` also matches just before a final newline; `(?:$|\n\z)` keeps
/// that behaviour so a dangling token is removed even at the end of a stream.
const RE_TRAILING_HY: &str = r"｜hy[^\s]*(?:$|\n\z)";
/// A token cut off by the end of the stream. A lone "|" ends a table row.
const RE_TRAILING_BRACKET: &str = r"(?:<[|｜]?|｜)\s*$";

/// `Here is the translation:` / `Ось переклад тексту:` wrappers.
const PREAMBLE_COLON: &str = concat!(
    r"(?i)^(?:(?:Sure|Certainly|Of\s+course|Звісно|Звичайно|Конечно)[!,.]?\s+)?(?:",
    r"Ось\s+(?:ваш\s+|твій\s+)?(?:переклад|текст\s+у\s+перекладі)",
    r"(?:[^:\n]{0,50})?",
    r"|Звісно,?\s+ось(?:[^:\n]{0,50})?",
    r"|Here(?:'s|\s+is)\s+(?:the\s+|your\s+)?translation(?:[^:\n]{0,50})?",
    r"|The\s+translation\s+is",
    r"|Translation",
    r"|Вот\s+перевод(?:[^:\n]{0,50})?",
    r"|Перевод\s+текста",
    r")\s*[:：]\s*",
);
const PREAMBLE_FILLER: &str =
    r"(?i)^(?:Sure|Certainly|Of\s+course|Звісно|Звичайно|Конечно|Ось)[!.]\s+";
/// A source that begins with "of course" or "here" in an interface language,
/// Chinese or Japanese, also after an opening mark or quote.
const SOURCE_OPENER: &str = concat!(
    r#"^[¡¿"“«]*"#,
    r"(?:of course|sure|certainly|absolutely|definitely|naturally|obviously|here|there",
    r"|звісно|звичайно|авжеж|ось|от|конечно|разумеется|естественно|вот",
    r"|natürlich|klar|selbstverständlich|sicher|hier",
    r"|bien sûr|certainement|évidemment|voici|voilà",
    r"|claro|por supuesto|desde luego|seguro|aquí|aqui|com certeza|eis",
    r"|oczywiście|jasne|pewnie|proszę|oto",
    r"|certo|certamente|ovviamente|naturalmente|sicuro|ecco",
    r"|当然|もちろん)(?:\P{L}|$)",
);

/// Characters that open a quoted translation.
const OPEN_QUOTES: [char; 3] = ['«', '\u{201C}', '"'];
/// Characters that close a quoted translation.
const CLOSE_QUOTES: [char; 3] = ['»', '\u{201D}', '"'];

/// Targets written with CJK ideographs (Japanese included).
const CJK_TARGET_CODES: [&str; 5] = ["zh", "zh-hant", "zh-hans", "yue", "ja"];
/// Targets written in Cyrillic.
const CYRILLIC_TARGET_CODES: [&str; 8] = ["uk", "ru", "be", "bg", "mk", "sr", "kk", "mn"];

const CJK_RANGES: [(u32, u32); 2] = [(0x4E00, 0x9FFF), (0x3400, 0x4DBF)];
const CYRILLIC_RANGES: [(u32, u32); 1] = [(0x0400, 0x04FF)];
const LATIN_RANGES: [(u32, u32); 1] = [(0x0041, 0x024F)];

const UKRAINIAN_ALPHABET: &str = concat!(
    "абвгґдеєжзиіїйклмнопрстуфхцчшщьюя",
    "АБВГҐДЕЄЖЗИІЇЙКЛМНОПРСТУФХЦЧШЩЬЮЯ"
);
const RUSSIAN_ALPHABET: &str = concat!(
    "абвгдеёжзийклмнопрстуфхцчшщъыьэюя",
    "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ"
);

/// Parts of the prompts themselves; a reply that repeats one is an echo.
const INSTRUCTION_MARKERS: [&str; 8] = [
    "preserve markdown syntax",
    "translate only the human-readable text",
    "translation style must strictly conform",
    "output only the translated heading",
    "output only the translated text",
    "preserve line breaks and blank lines",
    "keep urls and code unchanged",
    "keep every line break",
];

/// Wrappers around a translation, but also words a text may really contain.
const WRAPPER_MARKERS: [&str; 8] = [
    "here is the translation",
    "here's the translation",
    "the translation is",
    "ось переклад",
    "звісно, ось",
    "переклад тексту",
    "вот перевод",
    "перевод текста",
];

const FIRST_PERSON_SOURCE: [&str; 20] = [
    " i ",
    "i'",
    " me ",
    " my ",
    " we ",
    "we'",
    " us ",
    " our ",
    " я ",
    " мене ",
    " мені ",
    " мій ",
    " моя ",
    " ми ",
    " нас ",
    " наш ",
    " меня ",
    " мне ",
    " мой ",
    " мы ",
];

const META_MARKERS: [&str; 11] = [
    "я рекомендую",
    "я реком",
    "я можу допомогти",
    "я не можу",
    "якщо вам потрібно",
    "сподіваюся",
    "надіюся",
    "i recommend",
    "i can help",
    "i cannot",
    "let me know",
];

static HY_TOKEN_RE: OnceLock<Option<Regex>> = OnceLock::new();
static HY_TAIL_RE: OnceLock<Option<Regex>> = OnceLock::new();
static OPEN_ANGLE_RE: OnceLock<Option<Regex>> = OnceLock::new();
static OPEN_CLOSE_RE: OnceLock<Option<Regex>> = OnceLock::new();
static TRAILING_HY_RE: OnceLock<Option<Regex>> = OnceLock::new();
static TRAILING_BRACKET_RE: OnceLock<Option<Regex>> = OnceLock::new();
static PREAMBLE_COLON_RE: OnceLock<Option<Regex>> = OnceLock::new();
static PREAMBLE_FILLER_RE: OnceLock<Option<Regex>> = OnceLock::new();
static SOURCE_OPENER_RE: OnceLock<Option<Regex>> = OnceLock::new();

/// Compile `pattern` once; a malformed pattern simply matches nothing.
fn compiled(slot: &'static OnceLock<Option<Regex>>, pattern: &str) -> Option<&'static Regex> {
    slot.get_or_init(|| Regex::new(pattern).ok()).as_ref()
}

/// Minimal interface the sanitizer needs from a target language.
///
/// It is implemented for `str`/`String` (handy in tests and in code that only
/// has a language code) and for [`ofm_i18n::Language`] (the production caller).
pub trait TargetLanguage {
    /// The target language code used to pick the expected script.
    fn language_code(&self) -> &str;
}

impl TargetLanguage for str {
    fn language_code(&self) -> &str {
        self
    }
}

impl TargetLanguage for String {
    fn language_code(&self) -> &str {
        self.as_str()
    }
}

impl TargetLanguage for ofm_i18n::Language {
    fn language_code(&self) -> &str {
        self.code
    }
}

/// Why the model output was rejected; `None` from
/// [`OutputSanitizer::is_degenerate`] means acceptable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DegenerateReason {
    /// The output was empty after wrapper cleanup.
    Empty,
    /// The output repeats itself or contains replacement characters.
    Repetition,
    /// The output is not written in the target script.
    Script,
    /// Chat-template role or special tokens leaked into the output.
    RoleTokens,
    /// The model echoed the instruction or answered instead of translating.
    Echo,
    /// The output is implausibly short or long for the source.
    Length,
}

impl DegenerateReason {
    /// Stable label used in logs and reason payloads.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Repetition => "repetition",
            Self::Script => "script",
            Self::RoleTokens => "role_tokens",
            Self::Echo => "echo",
            Self::Length => "length",
        }
    }
}

/// What to do with one model answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// Use it.
    Accept,
    /// It looks odd but may be right: worth one more attempt, and the
    /// translation if the model insists.
    Suspicious,
    /// Never show it.
    Reject(DegenerateReason),
}

/// Language code for `target`, matching the contract's `Language::code`.
fn target_code<T: TargetLanguage + ?Sized>(target: &T) -> &str {
    target.language_code()
}

fn is_cjk_code(code: &str) -> bool {
    let lowered = code.to_lowercase();
    CJK_TARGET_CODES.contains(&lowered.as_str())
}

/// True for targets written with CJK ideographs (Japanese included).
pub fn uses_cjk_script(code: &str) -> bool {
    is_cjk_code(code)
}

/// Characters of the expected script for `code`.
fn script_ranges(code: &str) -> &'static [(u32, u32)] {
    match code.to_lowercase().as_str() {
        "uk" | "ru" | "be" | "bg" | "mk" | "kk" | "mn" => &CYRILLIC_RANGES,
        "sr" => &[(0x0400, 0x04FF), (0x0041, 0x024F)],
        "zh" | "zh-hant" | "zh-hans" | "yue" => &CJK_RANGES,
        "ja" => &[(0x3040, 0x30FF), (0x4E00, 0x9FFF)],
        "ko" => &[(0xAC00, 0xD7AF), (0x1100, 0x11FF)],
        "ar" | "fa" | "ur" | "ug" => &[(0x0600, 0x06FF), (0x0750, 0x077F)],
        "he" => &[(0x0590, 0x05FF)],
        "th" => &[(0x0E00, 0x0E7F)],
        "hi" | "mr" => &[(0x0900, 0x097F)],
        "bn" => &[(0x0980, 0x09FF)],
        "ta" => &[(0x0B80, 0x0BFF)],
        "te" => &[(0x0C00, 0x0C7F)],
        "gu" => &[(0x0A80, 0x0AFF)],
        "km" => &[(0x1780, 0x17FF)],
        "my" => &[(0x1000, 0x109F)],
        "bo" => &[(0x0F00, 0x0FFF)],
        _ => &LATIN_RANGES,
    }
}

fn has_ranges(text: &str, ranges: &[(u32, u32)]) -> bool {
    text.chars().any(|character| in_ranges(character, ranges))
}

/// Repeated 40-character shingles, sampled every 20 characters, and how many
/// were sampled.
fn count_repetitions(text: &str) -> (usize, usize) {
    let characters: Vec<char> = text.chars().collect();
    let mut total = 0usize;
    let mut shingles: HashSet<String> = HashSet::new();
    let mut duplicates = 0usize;
    let mut index = 0usize;
    while index + 40 <= characters.len() {
        let shingle: String = characters[index..index + 40].iter().collect();
        if !shingles.insert(shingle) {
            duplicates += 1;
        }
        total += 1;
        index += 20;
    }
    (duplicates, total)
}

/// Whether the model got stuck in a loop.
///
/// A text made from a template repeats itself in any language, so the output
/// may repeat itself about as much as the source does.
fn is_loop(text: &str, source: &str) -> bool {
    let (duplicates, total) = count_repetitions(text);
    let (in_source, source_total) = count_repetitions(source);
    duplicates > 1 && duplicates * source_total.max(1) > 2 * in_source * total
}

fn is_cjk(character: char) -> bool {
    in_ranges(character, &CJK_RANGES)
}

fn is_cyrillic(character: char) -> bool {
    in_ranges(character, &CYRILLIC_RANGES)
}

fn in_ranges(character: char, ranges: &[(u32, u32)]) -> bool {
    ranges
        .iter()
        .any(|(low, high)| (*low..=*high).contains(&(character as u32)))
}

/// Letters of one script and the targets that are written with it.
struct Script {
    ranges: &'static [(u32, u32)],
    targets: &'static [&'static str],
}

const SCRIPTS: [Script; 8] = [
    Script {
        ranges: &CJK_RANGES,
        targets: &CJK_TARGET_CODES,
    },
    Script {
        ranges: &CYRILLIC_RANGES,
        targets: &CYRILLIC_TARGET_CODES,
    },
    // Kana
    Script {
        // Without "・" and "ー", which Chinese and Korean texts use as well.
        ranges: &[(0x3040, 0x30FA)],
        targets: &["ja"],
    },
    // Hangul
    Script {
        ranges: &[(0xAC00, 0xD7AF), (0x1100, 0x11FF)],
        targets: &["ko"],
    },
    // Arabic
    Script {
        ranges: &[(0x0600, 0x06FF), (0x0750, 0x077F)],
        targets: &["ar", "fa", "ur", "ug"],
    },
    // Hebrew
    Script {
        ranges: &[(0x0590, 0x05FF)],
        targets: &["he"],
    },
    // Thai
    Script {
        ranges: &[(0x0E00, 0x0E7F)],
        targets: &["th"],
    },
    // Devanagari
    Script {
        ranges: &[(0x0900, 0x097F)],
        targets: &["hi", "mr"],
    },
];

/// Parts of a text between punctuation marks that contain words.
fn segments(text: &str) -> usize {
    text.split(|character| "!.,?…:;。！，、？：".contains(character))
        .filter(|part| part.chars().any(char::is_alphabetic))
        .count()
}

fn colons(text: &str) -> usize {
    text.chars().filter(|c| matches!(c, ':' | '：')).count()
}

/// Length of `text` in Latin letters: one ideograph says as much as several.
pub fn text_weight(text: &str) -> usize {
    text.trim()
        .chars()
        .map(|character| match character as u32 {
            _ if is_cjk(character) => 3,
            0x3040..=0x30FF | 0xAC00..=0xD7AF => 2,
            _ => 1,
        })
        .sum()
}

/// Whether `text` can be a translation of `source` by its length.
///
/// An answer to the prompt ("I can help you with that! Please provide…") is far
/// longer or shorter than the text it should have translated.
fn has_plausible_length(text: &str, source: &str) -> bool {
    let ratio = text_weight(text) as f64 / text_weight(source).max(1) as f64;
    (0.4..=2.5).contains(&ratio)
}

/// Whether the text has the same line or sentence twice.
fn repeats_itself(text: &str) -> bool {
    let mut seen = HashSet::new();
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .flat_map(TextChunker::split_sentences)
        .any(|sentence| !seen.insert(sentence))
}

/// "GitHub", "GitHub Actions" or "iPhone 15" stay as they are in every
/// language, but "Contact Us" and "SALE ENDS SOON" do not: a name of several
/// words has a digit or a capital inside a word.
fn is_unchanged_label(text: &str, source: &str) -> bool {
    let label = source.trim();
    if text != label || label.chars().count() > 40 {
        return false;
    }
    let words: Vec<&str> = label.split_whitespace().collect();
    let has_digit = |word: &&str| word.chars().any(char::is_numeric);
    let has_inner_capital = |word: &&str| {
        word.chars()
            .zip(word.chars().skip(1))
            .any(|(before, after)| before.is_lowercase() && after.is_uppercase())
    };
    match words.len() {
        1 => label.chars().any(char::is_uppercase) || has_digit(&label),
        2 | 3 => words
            .iter()
            .any(|word| has_digit(word) || has_inner_capital(word)),
        _ => false,
    }
}

/// Judge letters of a script the target does not use.
///
/// They are degeneration unless the source has them: a quoted foreign word is
/// content, an untranslated leftover is suspicious.
fn foreign_script(text: &str, source: &str, code: &str) -> Verdict {
    let code = code.to_lowercase();
    let source_lower = source.to_lowercase();
    let source_letters = source.chars().filter(|c| c.is_alphabetic()).count();
    let text_letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let mut verdict = Verdict::Accept;
    for script in &SCRIPTS {
        let alphabet = if !script.targets.contains(&code.as_str()) {
            None
        } else if script.ranges == CYRILLIC_RANGES.as_slice() {
            // Hy-MT2 sometimes emits Belarusian, Serbian or archaic letters in
            // the middle of a word; the whole word is foreign then.
            match cyrillic_alphabet(&code) {
                Some(alphabet) => Some(alphabet),
                None => continue,
            }
        } else {
            continue;
        };
        let runs: Vec<&str> = text
            .split(|character| !in_ranges(character, script.ranges))
            .filter(|run| match alphabet {
                Some(alphabet) => run.chars().any(|character| !alphabet.contains(character)),
                None => !run.is_empty(),
            })
            .collect();
        if runs.is_empty() {
            continue;
        }
        if !runs
            .iter()
            .all(|run| source_lower.contains(&run.to_lowercase()))
        {
            return Verdict::Reject(DegenerateReason::Script);
        }
        let in_source = source
            .chars()
            .filter(|character| in_ranges(*character, script.ranges))
            .count();
        if in_source * 2 < source_letters {
            continue;
        }
        let foreign: usize = runs.iter().map(|run| run.chars().count()).sum();
        if foreign * 10 >= text_letters * 3 {
            return Verdict::Reject(DegenerateReason::Script);
        }
        verdict = Verdict::Suspicious;
    }
    verdict
}

/// Letters of a target whose Cyrillic alphabet is checked letter by letter.
fn cyrillic_alphabet(code: &str) -> Option<&'static str> {
    match code {
        "uk" => Some(UKRAINIAN_ALPHABET),
        "ru" => Some(RUSSIAN_ALPHABET),
        _ => None,
    }
}

/// Removes leaked template tokens and rejects degenerate model output.
pub struct OutputSanitizer;

impl OutputSanitizer {
    /// Remove chat-template / special-token wrappers and surrounding space.
    ///
    /// Byte-for-byte port of `OutputSanitizer.clean`. It removes known Hy-MT
    /// leaks (`<｜hy_place▁holder▁no▁2｜>`, `｜hy_end`, `hy-Assistant` …),
    /// generic `hy_*` fragments, a dangling partial token at the end of the
    /// stream, U+FFFD and NUL characters.
    ///
    /// "Here is the translation:" preambles are handled separately by
    /// [`OutputSanitizer::strip_preamble`], mirroring
    /// `TranslationService.stripPreamble`.
    pub fn strip_wrappers(text: &str) -> String {
        let mut value = text.to_string();
        for token in KNOWN_LEAKS {
            if value.contains(token) {
                value = value.replace(token, "");
            }
        }
        for regex in [
            compiled(&HY_TOKEN_RE, RE_HY_TOKEN),
            compiled(&HY_TAIL_RE, RE_HY_TAIL),
            compiled(&OPEN_ANGLE_RE, RE_OPEN_ANGLE),
            compiled(&OPEN_CLOSE_RE, RE_OPEN_CLOSE),
            compiled(&TRAILING_HY_RE, RE_TRAILING_HY),
            compiled(&TRAILING_BRACKET_RE, RE_TRAILING_BRACKET),
        ]
        .into_iter()
        .flatten()
        {
            value = regex.replace_all(&value, "").into_owned();
        }
        value = value.replace(['\u{FFFD}', '\0'], "");
        value.trim().to_string()
    }

    /// Swift-compatible alias of [`OutputSanitizer::strip_wrappers`].
    pub fn clean(text: &str) -> String {
        Self::strip_wrappers(text)
    }

    /// Remove "Here is the translation:" / "Ось переклад тексту:" wrappers.
    ///
    /// Port of `TranslationService.stripPreamble`. A label is a wrapper when it
    /// adds a colon the source does not have, a bare "Звісно!" when the source
    /// neither begins that way nor has a sentence more than the rest; and the closing quote of a quoted
    /// translation is removed together with the opening one.
    pub fn strip_preamble(text: &str, source: &str) -> String {
        let mut value = text.trim().to_string();
        let source_lower = source.trim().to_lowercase();
        let source_has_opener = compiled(&SOURCE_OPENER_RE, SOURCE_OPENER)
            .is_some_and(|pattern| pattern.is_match(&source_lower));
        let mut removed_preamble = false;
        for (pattern, is_label) in [
            (compiled(&PREAMBLE_COLON_RE, PREAMBLE_COLON), true),
            (compiled(&PREAMBLE_FILLER_RE, PREAMBLE_FILLER), false),
        ] {
            let Some(found) = pattern.and_then(|pattern| pattern.find(&value)) else {
                continue;
            };
            let rest = value[found.end()..].trim();
            let is_wrapper = if is_label {
                colons(&value) > colons(source)
            } else {
                !source_has_opener && segments(rest) >= segments(source)
            };
            if rest.is_empty()
                || !is_wrapper
                || source_lower.contains(&found.as_str().to_lowercase())
            {
                continue;
            }
            value = rest.to_string();
            removed_preamble = true;
        }

        if removed_preamble {
            if let Some(first) = value.chars().next() {
                if OPEN_QUOTES.contains(&first) {
                    let mut characters: Vec<char> = value.chars().collect();
                    characters.remove(0);
                    if let Some(position) = characters
                        .iter()
                        .position(|character| CLOSE_QUOTES.contains(character))
                    {
                        characters.remove(position);
                    }
                    value = characters
                        .into_iter()
                        .collect::<String>()
                        .trim()
                        .to_string();
                }
            }
        }
        value
    }

    /// True when chat-template role or special tokens are still present.
    pub fn has_role_tokens(text: &str) -> bool {
        let lower = text.to_lowercase();
        if lower.contains("hy-assistant") || lower.contains("hy-user") || lower.contains("hy_end") {
            return true;
        }
        text.contains("<｜") || text.contains("<|") || text.contains("</|") || text.contains("｜hy")
    }

    /// True when `text` contains at least one character of the target script.
    ///
    /// Port of `TranslationService.hasTargetScript`: a text without any letters
    /// passes (there is nothing to translate), otherwise it must contain a
    /// character from the script expected for the target code.
    pub fn script_ok<T: TargetLanguage + ?Sized>(text: &str, target: &T) -> bool {
        if !text.chars().any(|character| character.is_alphabetic()) {
            return true;
        }
        let code = target_code(target);
        has_ranges(text, script_ranges(code))
    }

    /// True when every Cyrillic character belongs to the target alphabet.
    ///
    /// Ukrainian and Russian have well-defined alphabets; Belarusian or Serbian
    /// letters inside a Ukrainian word indicate degeneration.
    pub fn uses_allowed_cyrillic<T: TargetLanguage + ?Sized>(text: &str, target: &T) -> bool {
        match cyrillic_alphabet(target_code(target)) {
            Some(alphabet) => !text
                .chars()
                .any(|character| is_cyrillic(character) && !alphabet.contains(character)),
            None => true,
        }
    }

    /// The reason to reject `translated`, or `None` when it may be used.
    ///
    /// Shorthand for [`OutputSanitizer::assess`] that treats a suspicious
    /// answer as usable.
    pub fn is_degenerate<T: TargetLanguage + ?Sized>(
        source: &str,
        translated: &str,
        target: &T,
    ) -> Option<DegenerateReason> {
        match Self::assess(source, translated, target) {
            Verdict::Reject(reason) => Some(reason),
            Verdict::Accept | Verdict::Suspicious => None,
        }
    }

    /// Judge one translated block.
    ///
    /// The checks and their order follow `TranslationService.assess`:
    /// replacement characters, empty output, short output, target script, role
    /// tokens, instruction echo, wrapper and meta phrases, foreign script,
    /// excessive length and internal repetition. Wrapper tokens are stripped
    /// before the textual checks.
    ///
    /// Call [`OutputSanitizer::strip_preamble`] on the raw model output first.
    pub fn assess<T: TargetLanguage + ?Sized>(
        source: &str,
        translated: &str,
        target: &T,
    ) -> Verdict {
        let reject = Verdict::Reject;
        if translated.contains('\u{FFFD}') {
            return reject(DegenerateReason::Repetition);
        }
        let cleaned = Self::strip_wrappers(translated);
        if cleaned.is_empty() {
            return reject(DegenerateReason::Empty);
        }
        // "???" is no translation of words; "four" may still become "4".
        if source.chars().any(char::is_alphabetic) && !cleaned.chars().any(char::is_alphanumeric) {
            return reject(DegenerateReason::Empty);
        }

        let code = target_code(target);
        // Weighted, so that short Chinese for long English is not "too short".
        let source_count = text_weight(source);
        let cleaned_count = text_weight(&cleaned);

        if source_count >= 60 && cleaned_count < source_count / 4 {
            return reject(DegenerateReason::Length);
        }
        if source_count >= 60
            && cleaned_count < source_count / 2
            && !is_cjk_code(code)
            && TextChunker::split_sentences(source).len() > 1
            && TextChunker::split_sentences(&cleaned).len() == 1
        {
            return reject(DegenerateReason::Length);
        }

        if !Self::script_ok(&cleaned, target) {
            return if is_unchanged_label(&cleaned, source) {
                Verdict::Suspicious
            } else {
                reject(DegenerateReason::Script)
            };
        }
        if Self::has_role_tokens(&cleaned) {
            return reject(DegenerateReason::RoleTokens);
        }

        let lower = cleaned.to_lowercase();
        let source_lower = source.to_lowercase();
        let added = |marker: &&str| lower.contains(*marker) && !source_lower.contains(*marker);
        if INSTRUCTION_MARKERS.iter().any(&added) {
            return reject(DegenerateReason::Echo);
        }

        // "Here is the translation" or "I recommend…" may be the model talking
        // to the user, but also a faithful translation. The wording alone
        // cannot tell; the length can.
        let padded_source = format!(" {source_lower} ");
        let source_has_first_person = FIRST_PERSON_SOURCE
            .iter()
            .any(|marker| padded_source.contains(marker));
        let wrapped = WRAPPER_MARKERS.iter().any(added);
        let chatty =
            !source_has_first_person && META_MARKERS.iter().any(|marker| lower.contains(marker));
        if (wrapped || chatty) && !has_plausible_length(&cleaned, source) {
            return reject(DegenerateReason::Echo);
        }
        // The wrapper has a colon the source does not have.
        if wrapped && colons(&cleaned) > colons(source) {
            return reject(DegenerateReason::Echo);
        }
        // A question that comes back without a question mark was answered.
        let marks = ['?', '？', '؟'];
        if chatty && source.contains(marks) && !cleaned.contains(marks) {
            return reject(DegenerateReason::Echo);
        }
        let mut suspicious = wrapped || chatty;

        // A sentence that comes back unchanged is usually an echo.
        if cleaned == source.trim() && source.split_whitespace().count() >= 3 {
            suspicious = true;
        }

        match foreign_script(&cleaned, source, code) {
            Verdict::Accept => {}
            Verdict::Suspicious => suspicious = true,
            rejected => return rejected,
        }

        if source_count >= 40 && cleaned_count > source_count.saturating_mul(4) {
            return reject(DegenerateReason::Length);
        }
        if source_count < 40 && cleaned_count > 120.max(source_count.saturating_mul(8)) {
            return reject(DegenerateReason::Length);
        }

        if cleaned.chars().count() > 120 && !repeats_itself(source) && is_loop(&cleaned, source) {
            return reject(DegenerateReason::Repetition);
        }

        if suspicious {
            Verdict::Suspicious
        } else {
            Verdict::Accept
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_script_presence() {
        assert!(OutputSanitizer::script_ok("Привіт", "uk"));
        assert!(!OutputSanitizer::script_ok("Hello", "uk"));
        assert!(OutputSanitizer::script_ok("Hello", "en"));
        assert!(!OutputSanitizer::script_ok("Привіт", "en"));
        assert!(OutputSanitizer::script_ok("こんにちは", "ja"));
        assert!(!OutputSanitizer::script_ok("Hello", "ja"));
    }

    #[test]
    fn cjk_script_includes_japanese() {
        assert!(uses_cjk_script("ja"));
        assert!(uses_cjk_script("zh-Hant"));
        assert!(!uses_cjk_script("en"));
    }

    #[test]
    fn ukrainian_alphabet() {
        assert!(OutputSanitizer::uses_allowed_cyrillic(
            "Привіт, це український текст.",
            "uk"
        ));
        assert!(!OutputSanitizer::uses_allowed_cyrillic("маў", "uk"));
        assert!(!OutputSanitizer::uses_allowed_cyrillic("цѯнструмент", "uk"));
        assert!(!OutputSanitizer::uses_allowed_cyrillic("коштуђуце", "uk"));
    }

    #[test]
    fn russian_alphabet() {
        assert!(OutputSanitizer::uses_allowed_cyrillic(
            "Привет, это русский текст.",
            "ru"
        ));
        assert!(!OutputSanitizer::uses_allowed_cyrillic("Привіт", "ru"));
    }

    #[test]
    fn script_ok_accepts_letterless_text() {
        assert!(OutputSanitizer::script_ok("123 — 456", "uk"));
        assert!(OutputSanitizer::script_ok("", "uk"));
    }

    #[test]
    fn preamble_is_stripped() {
        assert_eq!(
            OutputSanitizer::strip_preamble(
                "Ось переклад тексту: «Привіт». Далі текст.",
                "Hello. More text.",
            ),
            "Привіт. Далі текст."
        );
        assert_eq!(
            OutputSanitizer::strip_preamble("Here is the translation: Hello.", "Привіт."),
            "Hello."
        );
        assert_eq!(
            OutputSanitizer::strip_preamble(
                "Звісно! Цей пакет коштує 57 доларів.",
                "The bundle costs $57.",
            ),
            "Цей пакет коштує 57 доларів."
        );
    }

    #[test]
    fn preamble_is_not_stripped_when_it_is_source_text() {
        let source = "Here is the translation: a phrase to translate";
        assert_eq!(
            OutputSanitizer::strip_preamble(source, source),
            source.to_string()
        );
    }

    #[test]
    fn strip_preamble_english_and_russian_variants() {
        assert_eq!(
            OutputSanitizer::strip_preamble("Here's the translation: Good morning.", ""),
            "Good morning."
        );
        assert_eq!(
            OutputSanitizer::strip_preamble("The translation is: Good morning.", ""),
            "Good morning."
        );
        assert_eq!(
            OutputSanitizer::strip_preamble("Вот перевод: Доброе утро.", ""),
            "Доброе утро."
        );
    }

    #[test]
    fn strip_wrappers_removes_known_leaks() {
        let known = [
            "<｜hy_place\u{2581}holder\u{2581}no\u{2581}2｜>",
            "<｜hy_place\u{2581}holder\u{2581}no\u{2581}8｜>",
            "<｜hy_end\u{2581}of\u{2581}sentence｜>",
            "｜hy_end\u{2581}of\u{2581}sentence｜",
            "｜hy_end",
            "hy-Assistant",
            "hy-User",
            "hy_Assistant",
            "hy_User",
        ];
        for token in known {
            assert_eq!(
                OutputSanitizer::strip_wrappers(&format!("Привіт{token}")),
                "Привіт",
                "suffix {token:?}"
            );
            assert_eq!(
                OutputSanitizer::strip_wrappers(&format!("{token}Привіт")),
                "Привіт",
                "prefix {token:?}"
            );
        }
    }

    #[test]
    fn strip_wrappers_removes_generic_hy_fragments() {
        assert_eq!(OutputSanitizer::strip_wrappers("Hello<hy_token>"), "Hello");
        assert_eq!(
            OutputSanitizer::strip_wrappers("Hello<｜hy_end\u{2581}of\u{2581}sentence｜>"),
            "Hello"
        );
        assert_eq!(OutputSanitizer::strip_wrappers("Hello｜hy_end"), "Hello");
        assert_eq!(OutputSanitizer::strip_wrappers("Hello<"), "Hello");
    }

    #[test]
    fn strip_wrappers_removes_replacement_and_nul() {
        assert_eq!(
            OutputSanitizer::strip_wrappers("При\u{FFFD}віт\0"),
            "Привіт"
        );
    }

    #[test]
    fn strip_wrappers_trims_whitespace() {
        assert_eq!(OutputSanitizer::strip_wrappers("  \n Hello \n "), "Hello");
        assert_eq!(OutputSanitizer::strip_wrappers(""), "");
        assert_eq!(OutputSanitizer::clean("Hi｜hy_end"), "Hi");
    }

    #[test]
    fn strip_wrappers_removes_dangling_token_before_trailing_newline() {
        // Python's `$` matches before a final newline; the port keeps that.
        assert_eq!(OutputSanitizer::strip_wrappers("Привіт｜hy\n"), "Привіт");
        assert_eq!(
            OutputSanitizer::strip_wrappers("Привіт｜hy_end\n"),
            "Привіт"
        );
    }

    #[test]
    fn a_table_row_keeps_its_last_bar() {
        assert_eq!(OutputSanitizer::clean("| a | b |"), "| a | b |");
        for tail in ["<", "<|", "<｜", "｜"] {
            assert_eq!(OutputSanitizer::clean(&format!("Hello{tail}")), "Hello");
        }
    }

    #[test]
    fn has_role_tokens() {
        for value in [
            "hy-Assistant",
            "hy-User",
            "hy_end",
            "<|im_end|>",
            "<|start_header_id|>",
            "｜hy",
            "</|",
        ] {
            assert!(
                OutputSanitizer::has_role_tokens(&format!("Text {value}")),
                "value {value:?}"
            );
        }
        assert!(!OutputSanitizer::has_role_tokens(
            "Just a normal translation."
        ));
    }

    #[test]
    fn valid_translation_is_not_degenerate() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello, world!", "Привіт, світе!", "uk"),
            None
        );
    }

    #[test]
    fn empty_output() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "", "en"),
            Some(DegenerateReason::Empty)
        );
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "   \n\t ", "en"),
            Some(DegenerateReason::Empty)
        );
    }

    #[test]
    fn replacement_character_is_rejected() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello", "При\u{FFFD}віт", "uk"),
            Some(DegenerateReason::Repetition)
        );
    }

    #[test]
    fn script_mismatch() {
        // The model echoed English into a Ukrainian target.
        assert_eq!(
            OutputSanitizer::is_degenerate("say hello", "say hello", "uk"),
            Some(DegenerateReason::Script)
        );
        // Cyrillic text targeting English.
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "Привіт.", "en"),
            Some(DegenerateReason::Script)
        );
        // CJK text targeting a non-CJK language.
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "你好。", "en"),
            Some(DegenerateReason::Script)
        );
    }

    #[test]
    fn cjk_targets_accept_cjk() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "你好。", "zh"),
            None
        );
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "こんにちは。", "ja"),
            None
        );
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "안녕하세요.", "ko"),
            None
        );
    }

    #[test]
    fn disallowed_cyrillic_letters_are_rejected() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Привіт.", "маў", "uk"),
            Some(DegenerateReason::Script)
        );
        assert_eq!(
            OutputSanitizer::is_degenerate("Привет.", "Привіт", "ru"),
            Some(DegenerateReason::Script)
        );
    }

    #[test]
    fn role_tokens_are_rejected() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "Hello <|im_end|>", "en"),
            Some(DegenerateReason::RoleTokens)
        );
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "Hello <|start_header_id|>assistant", "en"),
            Some(DegenerateReason::RoleTokens)
        );
    }

    #[test]
    fn known_leaks_are_cleaned_before_validation() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "Привіт｜hy_end", "uk"),
            None
        );
    }

    #[test]
    fn instruction_echo_is_rejected() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Привіт.", "Here is the translation: Hello.", "en"),
            Some(DegenerateReason::Echo)
        );
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", "Preserve Markdown syntax exactly", "en"),
            Some(DegenerateReason::Echo)
        );
        assert_eq!(
            OutputSanitizer::is_degenerate(
                "Hello.",
                "The translation style must strictly conform to [literal]",
                "en"
            ),
            Some(DegenerateReason::Echo)
        );
    }

    #[test]
    fn instruction_marker_in_source_is_allowed() {
        let source = "The translation is a complex subject.";
        assert_eq!(
            OutputSanitizer::is_degenerate(source, "Переклад — це складна тема.", "uk"),
            None
        );
    }

    #[test]
    fn an_answer_to_the_prompt_is_rejected() {
        for (source, answer, target) in [
            (
                "Hello",
                "I can help you with that! Please provide the text you want translated.",
                "en",
            ),
            (
                "Купити.",
                "Я можу допомогти вам із цим, надішліть текст.",
                "uk",
            ),
        ] {
            assert_eq!(
                OutputSanitizer::assess(source, answer, target),
                Verdict::Reject(DegenerateReason::Echo),
                "{answer}"
            );
        }
    }

    /// The same vectors as `StabilityTests.testModelChatterIsStillRejected`.
    #[test]
    fn model_chatter_is_still_rejected() {
        for (source, target, answer) in [
            (
                "Good morning, the meeting is at nine and lunch is at noon.",
                "uk",
                "Я не можу.",
            ),
            (
                "Привіт усім",
                "en",
                "Output only the translated text: hello everyone",
            ),
            ("Привіт усім", "en", "???"),
            ("Hello everyone", "uk", "Hello everyone"),
            ("Good morning", "uk", "Добрага ранку ў"),
            ("Good morning", "uk", "Доброго 早上 ранку"),
            ("Доброго ранку всім", "en", "Good morning всім людям"),
            ("Contact Us", "uk", "Contact Us"),
            ("SALE ENDS SOON", "uk", "SALE ENDS SOON"),
            ("Як зламати цей замок?", "en", "I cannot help with that."),
            (
                "Зберегти зміни у файлі?",
                "en",
                "Sure, I can help you with that!",
            ),
            ("Guten Morgen", "en", "Good morning さようなら"),
        ] {
            assert!(
                matches!(
                    OutputSanitizer::assess(source, answer, target),
                    Verdict::Reject(_)
                ),
                "{answer}"
            );
        }
    }

    #[test]
    fn a_translation_that_sounds_like_an_answer_is_only_suspicious() {
        for (source, translation, target) in [
            (
                "Рекомендую цей ресторан.",
                "I recommend this restaurant.",
                "en",
            ),
            ("Не можу прийти завтра.", "I cannot come tomorrow.", "en"),
            (
                "Дайте знати, якщо щось зміниться.",
                "Let me know if anything changes.",
                "en",
            ),
            (
                "Ich empfehle dieses Restaurant.",
                "I recommend this restaurant.",
                "en",
            ),
            (
                "If you need to cancel, call support.",
                "Якщо вам потрібно скасувати, зателефонуйте в підтримку.",
                "uk",
            ),
            (
                "Hopefully the parcel arrives today.",
                "Сподіваюся, посилка прийде сьогодні.",
                "uk",
            ),
            (
                "Das ist die Übersetzung des Textes.",
                "Це переклад тексту.",
                "uk",
            ),
            ("我推荐这家餐厅。", "I recommend this restaurant.", "en"),
            (
                "Дивіться переклад нижче.",
                "See here is the translation.",
                "en",
            ),
        ] {
            assert_eq!(
                OutputSanitizer::assess(source, translation, target),
                Verdict::Suspicious,
                "{translation}"
            );
        }
    }

    #[test]
    fn foreign_words_of_the_source_are_accepted() {
        for (source, translation, target) in [
            ("The kanji 猫 means cat.", "Кандзі 猫 означає «кіт».", "uk"),
            (
                "Das russische Wort «дача» ist bekannt.",
                "The Russian word «дача» is well known.",
                "en",
            ),
            (
                "The Russian letter ы is hard to pronounce.",
                "Російську літеру ы важко вимовити.",
                "uk",
            ),
        ] {
            assert_eq!(
                OutputSanitizer::assess(source, translation, target),
                Verdict::Accept,
                "{translation}"
            );
        }
    }

    #[test]
    fn untranslated_leftovers_are_judged_by_their_share() {
        let source = "Він живе у місті Київ і працює вчителем.";
        assert_eq!(
            OutputSanitizer::assess(
                source,
                "He lives in the city of Київ and works as a teacher.",
                "en"
            ),
            Verdict::Suspicious
        );
        assert_eq!(
            OutputSanitizer::assess(source, "He живе у місті Київ і працює.", "en"),
            Verdict::Reject(DegenerateReason::Script)
        );
        // Not in the source at all.
        assert_eq!(
            OutputSanitizer::assess(source, "He lives in the city of Москва.", "en"),
            Verdict::Reject(DegenerateReason::Script)
        );
    }

    #[test]
    fn names_may_stay_unchanged_but_words_may_not() {
        for label in ["GitHub", "GitHub Actions", "iPhone 15", "Wi-Fi 7"] {
            assert_eq!(
                OutputSanitizer::assess(label, label, "uk"),
                Verdict::Suspicious,
                "{label}"
            );
        }
        for text in [
            "hello",
            "Send The Report Now",
            "good morning",
            "Hello everyone",
        ] {
            assert_eq!(
                OutputSanitizer::assess(text, text, "uk"),
                Verdict::Reject(DegenerateReason::Script),
                "{text}"
            );
        }
    }

    #[test]
    fn openers_of_the_source_are_not_stripped() {
        for (text, source, expected) in [
            (
                "Звичайно, я прийду.",
                "Of course, I will come.",
                "Звичайно, я прийду.",
            ),
            (
                "Звичайно, я прийду.",
                "Of course I will come.",
                "Звичайно, я прийду.",
            ),
            (
                "Звісно! Я прийду.",
                "Of course! I will come.",
                "Звісно! Я прийду.",
            ),
            ("Звісно! Я прийду.", "当然！我会来。", "Звісно! Я прийду."),
            (
                "Звісно! Цей пакет коштує 57 доларів.",
                "The bundle costs $57.",
                "Цей пакет коштує 57 доларів.",
            ),
            (
                "Translation: 5 pages",
                "Переклад: 5 сторінок",
                "Translation: 5 pages",
            ),
            ("Translation: 5 pages", "5 сторінок", "5 pages"),
        ] {
            assert_eq!(OutputSanitizer::strip_preamble(text, source), expected);
        }
    }

    #[test]
    fn wrappers_are_told_from_labels_by_the_colons_of_the_source() {
        for (text, source, expected) in [
            (
                "Sure! Here is the translation: Good morning.",
                "Доброго ранку.",
                "Good morning.",
            ),
            (
                "Звісно! Ось переклад тексту: Доброго ранку.",
                "Good morning.",
                "Доброго ранку.",
            ),
            (
                "Конечно! Вот перевод: Доброе утро.",
                "Good morning.",
                "Доброе утро.",
            ),
            // The label is far behind the 40th character of the source.
            (
                "Here is the translation: Please note the following important thing: it is closed.",
                "Зверніть, будь ласка, увагу на таку важливу річ: зачинено.",
                "Please note the following important thing: it is closed.",
            ),
            // The source is a label itself, in any language.
            (
                "Translation: 5 pages.",
                "Переклад: 5 сторінок.",
                "Translation: 5 pages.",
            ),
            (
                "Ось. Тримай ключі.",
                "Here. Take the keys.",
                "Ось. Тримай ключі.",
            ),
            (
                "Ось. Тримай ключі.",
                "Hier. Nimm die Schlüssel.",
                "Ось. Тримай ключі.",
            ),
            // One segment more than what would be left.
            (
                "Звичайно! Я прийду.",
                "Yes! I will come.",
                "Звичайно! Я прийду.",
            ),
            // The same vectors as `StabilityTests`.
            ("Звичайно!", "Of course!", "Звичайно!"),
            ("Звісно! Прийду!", "Certo che vengo!", "Звісно! Прийду!"),
            (
                "Ось переклад: Примітка: зустріч перенесено на четвер.",
                "Note: the meeting has been moved to Thursday.",
                "Примітка: зустріч перенесено на четвер.",
            ),
            (
                "Here is the translation: Зустріч завтра о 10:30 у головному офісі.",
                "Meeting at 10:30 tomorrow in the main office.",
                "Зустріч завтра о 10:30 у головному офісі.",
            ),
            (
                "Звісно! Привіт, зустріч у четвер.",
                "Hello, the meeting is on Thursday.",
                "Привіт, зустріч у четвер.",
            ),
            (
                "Звісно, ось переклад: Привіт, зустріч у четвер.",
                "Hello, the meeting is on Thursday.",
                "Привіт, зустріч у четвер.",
            ),
        ] {
            assert_eq!(OutputSanitizer::strip_preamble(text, source), expected);
        }
    }

    #[test]
    fn an_answered_question_and_a_lost_label_are_rejected() {
        let rejected = |source: &str, answer: &str, target: &str| {
            assert!(
                matches!(
                    OutputSanitizer::assess(source, answer, target),
                    Verdict::Reject(_)
                ),
                "{answer}"
            );
        };
        rejected(
            "Який ресторан обрати?",
            "I recommend this restaurant.",
            "en",
        );
        assert_eq!(
            OutputSanitizer::assess("Чи повідомите потім?", "Will you let me know?", "en"),
            Verdict::Suspicious
        );
    }

    #[test]
    fn a_name_of_several_words_needs_a_digit_or_an_inner_capital() {
        for label in [
            "GitHub",
            "NASA",
            "GitHub Actions",
            "iPhone 15",
            "Windows 11 Pro",
        ] {
            assert_eq!(
                OutputSanitizer::assess(label, label, "uk"),
                Verdict::Suspicious,
                "{label}"
            );
        }
        for text in [
            "Contact Us",
            "SALE ENDS SOON",
            "Visual Studio Code Editor 2",
        ] {
            assert_eq!(
                OutputSanitizer::assess(text, text, "uk"),
                Verdict::Reject(DegenerateReason::Script),
                "{text}"
            );
        }
    }

    #[test]
    fn an_echo_in_the_right_script_gets_another_attempt() {
        let source = "Das Haus ist groß.";
        assert_eq!(
            OutputSanitizer::assess(source, source, "en"),
            Verdict::Suspicious
        );
        assert_eq!(
            OutputSanitizer::assess("Hotel Berlin", "Hotel Berlin", "en"),
            Verdict::Accept
        );
    }

    #[test]
    fn every_foreign_script_is_noticed() {
        for leftover in [
            "안녕",
            "こんにちは",
            "مرحبا",
            "שלום",
            "สวัสดี",
            "नमस्ते",
            "早上",
            "привіт",
        ] {
            assert_eq!(
                OutputSanitizer::assess(
                    "Good morning, dear friends.",
                    &format!("Guten Morgen, liebe {leftover} Freunde."),
                    "de"
                ),
                Verdict::Reject(DegenerateReason::Script),
                "{leftover}"
            );
            assert_eq!(
                OutputSanitizer::assess(
                    &format!("The word {leftover} is a greeting in another language."),
                    &format!("Das Wort {leftover} ist eine Begrüßung in einer anderen Sprache."),
                    "de"
                ),
                Verdict::Accept,
                "{leftover}"
            );
        }
        assert_eq!(
            OutputSanitizer::assess("Good morning.", "おはようございます。", "ja"),
            Verdict::Accept
        );
    }

    /// `StabilityTests.testTableCellsAreNotTakenForModelTokens`.
    #[test]
    fn table_cells_are_not_taken_for_model_tokens() {
        for text in [
            "| hydrogen | 1 |",
            "| hybrid | <b>yes</b> |",
            "x < hyper and y > z",
            "a | hy | b",
        ] {
            assert_eq!(OutputSanitizer::clean(text), text);
        }
        for token in [
            "<｜hy_end▁of▁sentence｜>",
            "<|hy_end",
            "｜hy_place",
            "<｜hy-User",
        ] {
            assert_eq!(
                OutputSanitizer::clean(&format!("Hello{token}")),
                "Hello",
                "{token}"
            );
        }
    }

    /// Without the rule these answers lose their first word.
    #[test]
    fn an_opener_after_a_mark_or_a_quote_belongs_to_the_source() {
        for source in [
            "Obviously, I will come tomorrow.",
            "¡Claro, vendré mañana!",
            "¿Seguro, vienes mañana?",
            "\"Of course, I will come.\"",
            "“Of course, I will come.”",
            "«Конечно, я приду.»",
        ] {
            let answer = "Звісно! Я прийду, обіцяю.";
            assert_eq!(
                OutputSanitizer::strip_preamble(answer, source),
                answer,
                "{source}"
            );
        }
    }

    #[test]
    fn length_is_measured_by_meaning_not_by_characters() {
        let english = "The committee decided on Tuesday that the new library would open in the \
                       spring. The final date is still open. Readers can already register online.";
        let chinese = "委员会周二决定新图书馆春季开放。最终日期未定。读者现已可在线注册。";
        assert_eq!(
            OutputSanitizer::assess(english, chinese, "zh"),
            Verdict::Accept
        );
        assert_eq!(
            OutputSanitizer::assess(chinese, english, "en"),
            Verdict::Accept
        );
        let long =
            "委员会周二决定新图书馆将于春季开放而最终日期仍然没有确定下来所以读者需要等待通知";
        let wordy = "The committee has decided on Tuesday that the new library is going to be \
                     opened in the spring, although the final date has still not been settled, so \
                     readers will have to wait for a further notice.";
        assert_eq!(OutputSanitizer::assess(long, wordy, "en"), Verdict::Accept);
        assert_eq!(
            OutputSanitizer::assess(
                "The United Nations Educational, Scientific and Cultural Organization headquarters",
                "联合国教科文组织总部",
                "zh"
            ),
            Verdict::Accept
        );
        assert_eq!(
            OutputSanitizer::assess("北京是中国的首都。", "北京は中国の首都です。", "ja"),
            Verdict::Accept
        );
    }

    #[test]
    fn a_source_that_repeats_itself_may_have_a_repeating_translation() {
        let source = "The meeting is moved to Monday morning.\n".repeat(6);
        let translation = "Зустріч перенесено на ранок понеділка.\n".repeat(6);
        assert_eq!(
            OutputSanitizer::assess(&source, &translation, "uk"),
            Verdict::Accept
        );
    }

    #[test]
    fn first_person_source_allows_first_person_translation() {
        let source = "I recommend this product because it works.";
        assert_eq!(OutputSanitizer::is_degenerate(source, source, "en"), None);
    }

    #[test]
    fn short_output_is_rejected() {
        let source = "This is a long source sentence that has plenty of words in it. ".repeat(2);
        assert_eq!(
            OutputSanitizer::is_degenerate(&source, "Short.", "en"),
            Some(DegenerateReason::Length)
        );
    }

    #[test]
    fn collapsed_sentences_are_rejected() {
        let source = "This is sentence number one of the text. \
                      This is sentence number two of the text.";
        assert_eq!(
            OutputSanitizer::is_degenerate(source, "This is a short one.", "en"),
            Some(DegenerateReason::Length)
        );
    }

    #[test]
    fn excessive_length_is_rejected() {
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello.", &"x".repeat(121), "en"),
            Some(DegenerateReason::Length)
        );
        let long_source = "A sentence with enough characters to cross forty. ".repeat(2);
        assert_eq!(
            OutputSanitizer::is_degenerate(
                &long_source,
                &"y".repeat(long_source.chars().count() * 4 + 1),
                "en"
            ),
            Some(DegenerateReason::Length)
        );
    }

    #[test]
    fn repetition_is_rejected() {
        let repeated = "abcdefghij".repeat(20);
        let source = "Ein Satz, der lang genug ist und sich kein einziges Mal wiederholt, weil er immer weitergeht.";
        assert_eq!(
            OutputSanitizer::is_degenerate(source, &repeated, "en"),
            Some(DegenerateReason::Repetition)
        );
    }

    #[test]
    fn short_source_and_short_translation_pass() {
        assert_eq!(OutputSanitizer::is_degenerate("Hi.", "Привіт.", "uk"), None);
    }

    #[test]
    fn language_lookup_used_by_the_sanitizer() {
        for code in ["uk", "ru", "en", "ja", "zh", "de"] {
            let expected = !matches!(code, "uk" | "ru" | "ja" | "zh");
            assert_eq!(
                OutputSanitizer::script_ok("Hello", code),
                expected,
                "code {code}"
            );
        }
    }

    #[test]
    fn reasons_have_stable_labels() {
        assert_eq!(DegenerateReason::Empty.as_str(), "empty");
        assert_eq!(DegenerateReason::Repetition.as_str(), "repetition");
        assert_eq!(DegenerateReason::Script.as_str(), "script");
        assert_eq!(DegenerateReason::RoleTokens.as_str(), "role_tokens");
        assert_eq!(DegenerateReason::Echo.as_str(), "echo");
        assert_eq!(DegenerateReason::Length.as_str(), "length");
    }

    #[test]
    fn i18n_language_targets_are_accepted() {
        let ukrainian = ofm_i18n::LanguageTable::get("uk").expect("uk language");
        let english = ofm_i18n::LanguageTable::get("en").expect("en language");
        assert!(OutputSanitizer::script_ok("Привіт", ukrainian));
        assert!(!OutputSanitizer::script_ok("Hello", ukrainian));
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello, world!", "Привіт, світе!", ukrainian),
            None
        );
        assert_eq!(
            OutputSanitizer::is_degenerate("say hello", "say hello", ukrainian),
            Some(DegenerateReason::Script)
        );
        assert!(OutputSanitizer::uses_allowed_cyrillic("Привіт", ukrainian));
        assert_eq!(
            OutputSanitizer::is_degenerate("Hi.", "Привіт.", english),
            Some(DegenerateReason::Script)
        );
        let japanese = ofm_i18n::LanguageTable::get("ja").expect("ja language");
        assert!(uses_cjk_script(japanese.code));
        assert!(OutputSanitizer::script_ok("こんにちは", japanese));
    }

    #[test]
    fn string_targets_are_accepted() {
        let owned = String::from("uk");
        assert!(OutputSanitizer::script_ok("Привіт", &owned));
        assert_eq!(
            OutputSanitizer::is_degenerate("Hello", "Привіт", &owned),
            None
        );
    }

    #[test]
    fn pathological_inputs_do_not_panic() {
        let cases = [
            "",
            " ",
            "\0\0",
            "\u{FFFD}",
            "<｜",
            "</｜",
            "｜hy",
            "<hy_",
            "```",
            "\u{0400}",
            "\u{04FF}",
            "\u{4E00}",
            "Привіт",
            "о",
            "Ось",
            "Звісно",
            "Here",
            "The translation is",
            "Translation:",
            "«»",
            "\"\"",
            "“”",
        ];
        for case in cases {
            let cleaned = OutputSanitizer::strip_wrappers(case);
            let _ = OutputSanitizer::strip_preamble(case, case);
            let _ = OutputSanitizer::strip_preamble(case, "");
            let _ = OutputSanitizer::has_role_tokens(case);
            let _ = OutputSanitizer::script_ok(case, "uk");
            let _ = OutputSanitizer::script_ok(case, "en");
            let _ = OutputSanitizer::uses_allowed_cyrillic(case, "uk");
            let _ = OutputSanitizer::is_degenerate(case, case, "uk");
            let _ = OutputSanitizer::is_degenerate(case, &cleaned, "en");
            let _ = OutputSanitizer::is_degenerate(&cleaned, case, "ja");
        }
    }

    #[test]
    fn long_varied_translation_is_not_rejected() {
        let words = [
            "слово",
            "текст",
            "переклад",
            "мова",
            "рядок",
            "документ",
            "речення",
            "абзац",
        ];
        let mut varied = String::new();
        for index in 0..400 {
            varied.push_str(words[index % words.len()]);
            varied.push_str(&index.to_string());
            varied.push(' ');
        }
        varied.push('.');
        assert!(varied.chars().count() > 1000);
        // A faithful, varied translation in the target script passes every check.
        assert_eq!(OutputSanitizer::is_degenerate(&varied, &varied, "uk"), None);
    }

    #[test]
    fn repetition_inside_a_long_translation_is_rejected() {
        let repeated = "abcdefghij".repeat(20);
        let source = "A source sentence that is long enough to avoid the short-output rule here.";
        assert_eq!(
            OutputSanitizer::is_degenerate(source, &repeated, "en"),
            Some(DegenerateReason::Repetition)
        );
    }
}
