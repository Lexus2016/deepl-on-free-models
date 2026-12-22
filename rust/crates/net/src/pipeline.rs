//! Per-line helpers: Markdown detection, mixed id/description lines, output
//! validation and source-language prefixes.
//!
//! These are the pure functions of `translation.py`; everything async lives in
//! [`crate::translator`].

use std::sync::OnceLock;

use fancy_regex::Regex;

use ofm_i18n::Language;
use ofm_text::{OutputSanitizer, TextChunk, TextChunker, TokenRestorer, Verdict};

const INLINE_CODE: &str = r"(?<!`)(`+)(?!`)(.*?)(?<!`)\1(?!`)";
const MARKDOWN_LINK: &str = r"\[([^\]]+)\]\(([^)\s]+)\)";

fn inline_code() -> &'static Regex {
    static INLINE: OnceLock<Regex> = OnceLock::new();
    INLINE.get_or_init(|| Regex::new(INLINE_CODE).expect("valid inline code regex"))
}

#[derive(PartialEq, Eq)]
pub(crate) struct TableRow {
    separators: usize,
    leading: bool,
    trailing: bool,
    delimiter: bool,
    nonempty_cells: Vec<bool>,
}

impl TableRow {
    fn columns(&self) -> usize {
        self.separators + 1 - usize::from(self.leading) - usize::from(self.trailing)
    }
}

/// Read the shape of a pipe-separated Markdown row without interpreting its cells.
pub(crate) fn table_row(line: &str) -> Option<TableRow> {
    if !line.contains('|') {
        return None;
    }
    let without_code = inline_code().replace_all(line, "x");
    let line = without_code.trim();
    let mut separators = Vec::new();
    let mut escaped = false;
    for (offset, character) in line.bytes().enumerate() {
        if character == b'\\' {
            escaped = !escaped;
            continue;
        }
        if character == b'|' && !escaped {
            separators.push(offset);
        }
        escaped = false;
    }
    let leading = *separators.first()? == 0;
    let trailing = *separators.last()? + 1 == line.len();
    let mut start = 0;
    let mut delimiter = true;
    let mut nonempty_cells = Vec::new();
    for end in separators.iter().copied().chain([line.len()]) {
        let cell = line[start..end].trim();
        let outside_edge = end == 0 || (end == line.len() && trailing);
        start = end + 1;
        if outside_edge {
            continue;
        }
        nonempty_cells.push(!cell.is_empty());
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        delimiter &= !cell.is_empty() && cell.bytes().all(|character| character == b'-');
    }
    Some(TableRow {
        separators: separators.len(),
        leading,
        trailing,
        delimiter,
        nonempty_cells,
    })
}

/// Mark the source lines belonging to tables with a header and alignment row.
pub(crate) fn markdown_table_lines(text: &str) -> Vec<usize> {
    let mut lines = TextChunker::lines_with_code(text).enumerate().peekable();
    let mut table_lines = Vec::new();
    let mut in_table = false;
    while let Some((index, (line, code))) = lines.next() {
        let Some(row) = (!code).then(|| table_row(line)).flatten() else {
            in_table = false;
            continue;
        };
        if !in_table && !row.delimiter {
            in_table = lines.peek().is_some_and(|(_, (next, code))| {
                !code
                    && table_row(next)
                        .is_some_and(|next| next.delimiter && next.columns() == row.columns())
            });
        }
        if in_table {
            table_lines.push(index);
        }
    }
    table_lines
}

/// Identify table rows in the legacy chunk list without breaking long rows.
pub(crate) fn translation_chunks(text: &str) -> (Vec<TextChunk>, Vec<usize>) {
    let table_lines = markdown_table_lines(text);
    let chunks = TextChunker::split_preserving(text, |position| {
        table_lines.binary_search(&position).is_ok()
    });
    let mut table_chunks = Vec::new();
    if !table_lines.is_empty() {
        let mut position = text
            .lines()
            .take_while(|line| line.trim().is_empty())
            .count();
        for (index, chunk) in chunks.iter().enumerate() {
            position += chunk
                .separator_before
                .bytes()
                .filter(|&byte| byte == b'\n')
                .count();
            if table_lines.binary_search(&position).is_ok() {
                table_chunks.push(index);
            }
            position += chunk.text.bytes().filter(|&byte| byte == b'\n').count();
        }
    }
    (chunks, table_chunks)
}

pub(crate) fn preserves_table_row(source: &str, translated: &str) -> bool {
    table_row(source) == table_row(translated)
        && inline_code()
            .find_iter(source)
            .filter_map(Result::ok)
            .map(|span| span.as_str())
            .eq(inline_code()
                .find_iter(translated)
                .filter_map(Result::ok)
                .map(|span| span.as_str()))
}

/// Python's `str.isalpha()`: a letter of category `L*`.
///
/// Rust's [`char::is_alphabetic`] follows the Unicode `Alphabetic` property,
/// which also covers letter-numbers such as `Ⅻ` (Nl) and some combining marks.
/// Python's predicate does not, so a roman-numeral-only line is passed through
/// untranslated by the reference implementation and must be here too.
pub(crate) fn is_letter(character: char) -> bool {
    character.is_alphabetic() && !character.is_numeric()
}

/// Python's `str.isspace()`.
///
/// The Unicode `White_Space` property ([`char::is_whitespace`]) misses the
/// ASCII separators U+001C–U+001F, which Python counts as whitespace.
pub(crate) fn is_python_space(character: char) -> bool {
    character.is_whitespace() || matches!(character, '\u{1c}'..='\u{1f}')
}

/// Python's `str.strip()`.
pub(crate) fn trim_python(text: &str) -> &str {
    text.trim_matches(is_python_space)
}

/// Python's `str.isdigit()` for the digit loops of the port.
fn is_digit(character: char) -> bool {
    character.is_numeric()
}

/// Split `text` like Python's `str.splitlines()`.
///
/// Rust's [`str::lines`] only knows `\n` and `\r\n`; Python also breaks on
/// `\r`, `\v`, `\f`, U+001C–U+001E, U+0085, U+2028 and U+2029.
fn python_lines(text: &str) -> Vec<&str> {
    fn is_break(character: char) -> bool {
        matches!(
            character,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        )
    }

    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut characters = text.char_indices().peekable();
    while let Some((offset, character)) = characters.next() {
        if !is_break(character) {
            continue;
        }
        lines.push(&text[start..offset]);
        let mut width = character.len_utf8();
        if character == '\r' {
            if let Some(&(_, next)) = characters.peek() {
                if next == '\n' {
                    characters.next();
                    width += 1;
                }
            }
        }
        start = offset + width;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// True when `text` looks like Markdown and the prompt should ask the model to
/// preserve its syntax. Byte-for-byte port of `MarkdownDetector.swift`.
fn markdown_patterns() -> &'static [Regex] {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            r"(?m)^\s{0,3}#{1,6}\s+\S",        // heading
            r"(?m)^\s{0,3}[-*+]\s+\S",         // unordered list
            r"(?m)^\s{0,3}\d+[.)]\s+\S",       // ordered list
            r"(?m)^\s{0,3}>\s+\S",             // block quote
            r"\*\*[^*\n]+\*\*",                // bold
            r"__[^_\n]+__",                    // bold
            r"(?<![\w*])\*[^*\n]+\*(?![\w*])", // italic
            r"(?<![\w_])_[^_\n]+_(?![\w_])",   // italic
            INLINE_CODE,                       // inline code
            MARKDOWN_LINK,                     // link
        ]
        .iter()
        .filter_map(|pattern| Regex::new(pattern).ok())
        .collect()
    })
}

/// True when `text` contains Markdown structure or inline formatting.
pub(crate) fn contains_markdown(text: &str) -> bool {
    markdown_patterns()
        .iter()
        .any(|pattern| pattern.is_match(text).unwrap_or(false))
}

/// Collapse whitespace runs that contain a newline into a single space.
///
/// Port of `re.sub(r"\s*\n\s*", " ", cleaned)` from the Python validator.
fn collapse_line_breaks(text: &str) -> String {
    static COLLAPSE: OnceLock<Option<Regex>> = OnceLock::new();
    let pattern = COLLAPSE.get_or_init(|| Regex::new(r"\s*\n\s*").ok());
    match pattern {
        Some(pattern) => pattern.replace_all(text, " ").into_owned(),
        None => text.to_string(),
    }
}

/// Split `"id, id — description"` so the ids stay byte-for-byte.
///
/// Returns `(keep, translatable)`: the id list plus its separator, and the
/// description that may be translated.
pub(crate) fn split_mixed_line(text: &str) -> Option<(String, String)> {
    const MARKER: &str = " \u{2014} ";
    let index = text.find(MARKER)?;
    let left = &text[..index];
    let right = trim_python(&text[index + MARKER.len()..]);
    if right.is_empty() {
        return None;
    }

    let latin = left
        .chars()
        .filter(|character| matches!(character, 'A'..='Z' | 'a'..='z' | '0'..='9' | '['..='`'))
        .count();
    let cyrillic = left
        .chars()
        .filter(|character| ('\u{0400}'..='\u{04FF}').contains(character))
        .count();
    if latin < 8 || latin <= cyrillic * 2 {
        return None;
    }

    let pieces: Vec<&str> = left.split(',').map(trim_python).collect();
    let looks_like_ids = !pieces.is_empty()
        && pieces.iter().all(|piece| {
            !piece.is_empty()
                && !piece.chars().any(is_python_space)
                && piece
                    .chars()
                    .any(|character| matches!(character, '/' | ':' | '.' | '-'))
                && piece.chars().any(is_digit)
        });
    if !looks_like_ids {
        return None;
    }
    Some((format!("{left}{MARKER}"), right.to_string()))
}

/// Structural Markdown fingerprint (`#`, `>`, bullets and ordered list items).
///
/// Used to reject a translation that dropped or invented structure.
pub(crate) fn markdown_structure(text: &str) -> Vec<String> {
    let mut structure = Vec::new();
    for line in python_lines(text) {
        let body = line.trim_start_matches([' ', '\t']);
        if body.is_empty() {
            continue;
        }
        let characters: Vec<char> = body.chars().collect();
        let first = characters[0];
        let mut prefix_length = 0;
        while prefix_length < characters.len() && characters[prefix_length] == first {
            prefix_length += 1;
        }
        let rest = &characters[prefix_length..];
        if matches!(first, '#' | '>') {
            if rest
                .first()
                .is_some_and(|character| is_python_space(*character))
            {
                structure.push(characters[..prefix_length].iter().collect());
            }
            continue;
        }
        if matches!(first, '-' | '+' | '*')
            && prefix_length == 1
            && rest
                .first()
                .is_some_and(|character| is_python_space(*character))
        {
            structure.push("bullet".to_string());
            continue;
        }
        let mut digits = 0;
        while digits < characters.len() && is_digit(characters[digits]) {
            digits += 1;
        }
        if digits > 0
            && digits < characters.len()
            && matches!(characters[digits], '.' | ')')
            && characters
                .get(digits + 1)
                .is_some_and(|character| is_python_space(*character))
        {
            structure.push("number".to_string());
        }
    }
    structure
}

/// Prefix the prompt with the detected source language, unless it is unknown.
pub(crate) fn with_source_language(prompt: String, source: Option<&Language>) -> String {
    match source {
        Some(language) if !language.is_auto() => {
            format!("The source language is {}. {prompt}", language.english_name)
        }
        _ => prompt,
    }
}

/// One model answer after cleanup and validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Candidate {
    /// A good translation.
    Accept(String),
    /// It looks odd: worth one more attempt.
    Suspicious(String),
    /// Unusable.
    Reject,
}

impl Candidate {
    /// The text of a good translation.
    pub(crate) fn accepted(&self) -> Option<&str> {
        match self {
            Self::Accept(text) => Some(text),
            Self::Suspicious(_) | Self::Reject => None,
        }
    }
}

/// Chooses between the answers of several attempts.
///
/// An odd answer gets one more chance with another wording. When the model
/// insists, or nothing better comes, the first odd answer is the translation.
#[derive(Default)]
pub(crate) struct CandidateSelector {
    suspect: Option<String>,
}

impl CandidateSelector {
    /// Start with the odd answer to an earlier request, if there was one.
    pub(crate) fn after(suspect: Option<&str>) -> Self {
        Self {
            suspect: suspect.map(str::to_string),
        }
    }

    /// Judge the next answer; `Some` ends the attempts.
    pub(crate) fn offer(&mut self, candidate: Candidate) -> Option<String> {
        match candidate {
            Candidate::Accept(text) => Some(text),
            Candidate::Reject => None,
            Candidate::Suspicious(text) => {
                if self.suspect.is_some() {
                    return self.suspect.take();
                }
                self.suspect = Some(text);
                None
            }
        }
    }

    /// The odd answer left over when the attempts ran out.
    pub(crate) fn into_suspect(self) -> Option<String> {
        self.suspect
    }
}

/// Clean and judge one candidate translation.
///
/// The U+FFFD guard runs on the raw stream first, then the preamble and the
/// chat-template wrappers are stripped, newlines are collapsed for single-line
/// blocks and [`OutputSanitizer::assess`] makes the final call.
pub(crate) fn validated(
    raw: &str,
    source: &str,
    target: &Language,
    preserve_line_breaks: bool,
) -> Candidate {
    if raw.contains('\u{FFFD}') {
        return Candidate::Reject;
    }
    let candidate = OutputSanitizer::strip_preamble(raw, source);
    let mut cleaned = OutputSanitizer::clean(&candidate);
    if !preserve_line_breaks {
        cleaned = collapse_line_breaks(&cleaned);
    }
    let cleaned = trim_python(&cleaned).to_string();
    if cleaned.is_empty() {
        return Candidate::Reject;
    }
    match OutputSanitizer::assess(source, &cleaned, target) {
        Verdict::Accept => Candidate::Accept(cleaned),
        Verdict::Suspicious => Candidate::Suspicious(cleaned),
        Verdict::Reject(_) => Candidate::Reject,
    }
}

/// Most lines sent as one block.
const BLOCK_LINES: usize = 20;
/// Most characters sent as one block.
const BLOCK_CHARS: usize = 1_500;
/// Longest line that shares a request with others.
const PLAIN_LINE_CHARS: usize = 400;

/// Consecutive chunks translated with one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    /// Chunk positions.
    pub(crate) chunks: std::ops::Range<usize>,
    /// The lines are one paragraph broken by width, not separate lines.
    pub(crate) wrapped: bool,
}

/// Group consecutive plain lines so that they share a request.
///
/// Port of `TranslationBlock.blocks`. Markdown, lists, tables, code and lines
/// without letters stay on their own: their structure is restored per line.
pub(crate) fn plan_blocks(chunks: &[TextChunk], table_chunks: &[usize]) -> Vec<Block> {
    let is_plain = |index: usize| {
        let chunk = &chunks[index];
        !chunk.is_code
            && chunk.prefix.is_empty()
            && table_chunks.binary_search(&index).is_err()
            && !TokenRestorer::contains_only_protected_text(&chunk.text)
            && chunk.text.chars().count() <= PLAIN_LINE_CHARS
            && !chunk.text.trim_start().starts_with(['•', '–', '—', '|'])
            && !contains_markdown(&chunk.text)
            && split_mixed_line(&chunk.text).is_none()
    };
    let mut blocks = Vec::new();
    let mut start = 0;
    while start < chunks.len() {
        let mut end = start + 1;
        if is_plain(start) {
            while end < chunks.len() && chunks[end].separator_before == "\n" && is_plain(end) {
                end += 1;
            }
        }
        while start < end {
            let count = block_length(&chunks[start..end]);
            blocks.push(Block {
                chunks: start..start + count,
                wrapped: is_hard_wrapped(&chunks[start..start + count]),
            });
            start += count;
        }
    }
    blocks
}

/// How many of these adjacent lines fit into the next block.
fn block_length(lines: &[TextChunk]) -> usize {
    let (mut count, mut characters, mut last_sentence) = (0, 0, 0);
    for line in lines.iter().take(BLOCK_LINES) {
        characters += line.text.chars().count();
        if count > 0 && characters > BLOCK_CHARS {
            break;
        }
        count += 1;
        if ends_sentence(&line.text) {
            last_sentence = count;
        }
    }
    // Do not cut a wrapped sentence in half when the limit hits.
    if count < lines.len() && last_sentence > 0 {
        last_sentence
    } else {
        count
    }
}

fn ends_sentence(text: &str) -> bool {
    text.chars()
        .rev()
        .find(|character| !"»”\"')］】]".contains(*character))
        .is_none_or(|last| ".!?…:;。！？".contains(last))
}

/// A field such as `name: John` or `path = /tmp`.
fn is_field(text: &str) -> bool {
    static FIELD: OnceLock<Option<Regex>> = OnceLock::new();
    FIELD
        .get_or_init(|| Regex::new(r"^[\p{L}\d .-]{1,30}[:=]\s").ok())
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(text).unwrap_or(false))
}

/// Whether adjacent lines are one paragraph broken at a fixed width.
///
/// Mail and PDF text is broken in the middle of sentences at an even width; a
/// list of short items or fields is not. Only the first may be joined.
fn is_hard_wrapped(lines: &[TextChunk]) -> bool {
    let widths = |lines: &[TextChunk]| -> Vec<usize> {
        lines.iter().map(|line| line.text.chars().count()).collect()
    };
    let Some((_, full_lines)) = lines.split_last() else {
        return false;
    };
    let widths = widths(full_lines);
    let (Some(shortest), Some(longest)) = (widths.iter().min(), widths.iter().max()) else {
        return false;
    };
    if *shortest < 40
        || shortest * 10 < longest * 6
        || lines.iter().filter(|line| is_field(&line.text)).count() > 1
    {
        return false;
    }
    let mut continued = 0;
    for (pair, width) in lines.windows(2).zip(&widths) {
        if ends_sentence(&pair[0].text) {
            continue;
        }
        if pair[1].text.starts_with(char::is_lowercase) {
            continued += 1;
        } else if *width < 50 {
            return false;
        }
    }
    continued > 0 && continued * 2 >= lines.len() - 1
}

/// A character of a script that is written without spaces.
fn stands_alone(character: char) -> bool {
    matches!(character as u32, 0x2E80..=0x9FFF | 0x0E00..=0x0E7F | 0xFF00..=0xFFEF)
}

/// Break `text` into as many lines as the source had, in the same proportions.
///
/// Lines break at spaces or between characters of a script without spaces,
/// never inside a word or an address. `None` when there are too few places.
pub(crate) fn rewrap(text: &str, source: &[TextChunk]) -> Option<Vec<String>> {
    struct Piece {
        text: String,
        after_space: bool,
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let mut after_space = false;
    let mut in_word = false;
    for character in text.chars() {
        if character.is_whitespace() {
            after_space = true;
            in_word = false;
            continue;
        }
        let alone = stands_alone(character);
        // Closing punctuation and Thai vowel signs stay with what they follow.
        let clings = !after_space
            && ("、。，．！？；：」』）》】〉〕］｝ーっゃゅょッャュョ…".contains(character)
                || matches!(character as u32, 0x0E30..=0x0E3A | 0x0E45..=0x0E4E));
        match pieces.last_mut() {
            Some(last) if clings || (in_word && !alone) => last.text.push(character),
            _ => pieces.push(Piece {
                text: character.to_string(),
                after_space,
            }),
        }
        after_space = false;
        in_word = !alone;
    }
    if pieces.len() < source.len() {
        return None;
    }

    let length = |piece: &Piece| piece.text.chars().count();
    let total: usize = pieces.iter().map(length).sum();
    let widths: Vec<usize> = source
        .iter()
        .map(|line| line.text.chars().count())
        .collect();
    let total_width = widths.iter().sum::<usize>().max(1);
    let mut lines = Vec::with_capacity(source.len());
    let (mut next, mut used, mut width) = (0, 0, 0);
    for (index, line_width) in widths.iter().enumerate() {
        width += line_width;
        let reserved = source.len() - index - 1;
        let mut line = String::new();
        // Take a piece when at least half of it fits before the break.
        while next < pieces.len() - reserved
            && (line.is_empty()
                || reserved == 0
                || (2 * used + length(&pieces[next])) * total_width <= 2 * total * width)
        {
            let piece = &pieces[next];
            if piece.after_space && !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&piece.text);
            used += length(piece);
            next += 1;
        }
        lines.push(line);
    }
    Some(lines)
}

/// Match a reply of several lines with its source and judge every line.
///
/// `None` when the lines, the code or the Markdown structure do not match.
pub(crate) fn validated_lines(
    raw: &str,
    source: &str,
    target: &Language,
) -> Option<Vec<Candidate>> {
    if raw.contains('\u{FFFD}') {
        return None;
    }
    let source = source.trim_matches('\n');
    let candidate = OutputSanitizer::strip_preamble(raw, source);
    let cleaned = TextChunker::normalize(&OutputSanitizer::clean(&candidate));
    let source_lines = TextChunker::lines_with_code(source);
    let table_lines = markdown_table_lines(source);
    let mut reply_lines = TextChunker::lines_with_code(&cleaned);
    let mut translated = Vec::new();

    static LINKS: OnceLock<Regex> = OnceLock::new();
    let inline = inline_code();
    let links = LINKS.get_or_init(|| Regex::new(MARKDOWN_LINK).expect("valid Markdown link regex"));
    for (index, (original, source_code)) in source_lines.enumerate() {
        let (line, reply_code) = reply_lines.next()?;
        let original_prose = inline.replace_all(original, "");
        if source_code || reply_code || !original_prose.chars().any(is_letter) {
            if source_code != reply_code
                || original.trim() != line.trim()
                || (source_code && original != line)
            {
                return None;
            }
            translated.push(Candidate::Accept(original.to_owned()));
            continue;
        }
        if TokenRestorer::contains_only_protected_text(original) {
            translated.push(Candidate::Accept(original.to_owned()));
            continue;
        }
        let restored = TokenRestorer::restore(original, line)?;
        let translated_prose = inline.replace_all(&restored, "");
        let source_structure = markdown_structure(original);
        if source_structure != markdown_structure(&restored)
            || (table_lines.binary_search(&index).is_ok()
                && table_row(original) != table_row(&restored))
            || (!source_structure.is_empty()
                && TextChunker::split(original)[0].prefix
                    != TextChunker::split(&restored)[0].prefix)
            || markdown_patterns().iter().any(|regex| {
                regex.find_iter(original_prose.as_ref()).count()
                    != regex.find_iter(translated_prose.as_ref()).count()
            })
            || inline
                .find_iter(original)
                .filter_map(Result::ok)
                .map(|m| m.as_str())
                .ne(inline
                    .find_iter(&restored)
                    .filter_map(Result::ok)
                    .map(|m| m.as_str()))
            || links
                .captures_iter(original_prose.as_ref())
                .filter_map(|capture| capture.ok()?.get(2))
                .map(|m| m.as_str())
                .ne(links
                    .captures_iter(translated_prose.as_ref())
                    .filter_map(|capture| capture.ok()?.get(2))
                    .map(|m| m.as_str()))
        {
            return None;
        }
        let original_prose = links.replace_all(&original_prose, "$1");
        let translated_prose = links.replace_all(&translated_prose, "$1");
        let text = TokenRestorer::preserve_trailing_punctuation(original, &restored);
        let prose = trim_python(&translated_prose);
        translated.push(
            match validated(&translated_prose, &original_prose, target, false) {
                Candidate::Accept(clean) if clean == prose => Candidate::Accept(text),
                Candidate::Suspicious(clean) if clean == prose => Candidate::Suspicious(text),
                _ => Candidate::Reject,
            },
        );
    }
    reply_lines.next().is_none().then_some(translated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ofm_i18n::LanguageTable;

    fn language(code: &str) -> &'static Language {
        LanguageTable::get(code).expect("language")
    }

    #[test]
    fn detects_headings_lists_and_inline_markup() {
        assert!(contains_markdown("# Title"));
        assert!(contains_markdown("- item"));
        assert!(contains_markdown("1. item"));
        assert!(contains_markdown("> quote"));
        assert!(contains_markdown("some **bold** text"));
        assert!(contains_markdown("a [link](https://example.test)"));
        assert!(contains_markdown("`code`"));
        assert!(!contains_markdown("plain sentence without markup"));
        assert!(!contains_markdown("2 * 3 = 6"));
    }

    #[test]
    fn collapses_newlines_into_single_spaces() {
        assert_eq!(collapse_line_breaks("a \n b"), "a b");
        assert_eq!(collapse_line_breaks("a\n\nb"), "a b");
        assert_eq!(collapse_line_breaks("no break"), "no break");
    }

    #[test]
    fn splits_a_mixed_id_and_description_line() {
        let line = "item-1, item-2 \u{2014} two things to translate";
        let (keep, rest) = split_mixed_line(line).expect("mixed");
        assert_eq!(keep, "item-1, item-2 \u{2014} ");
        assert_eq!(rest, "two things to translate");
        assert!(split_mixed_line("no separator here").is_none());
        assert!(split_mixed_line("a \u{2014} ").is_none());
        assert!(
            split_mixed_line("\u{041f}\u{0440}\u{0438}\u{0432}\u{0456}\u{0442} \u{2014} x")
                .is_none()
        );
    }

    #[test]
    fn unicode_predicates_follow_python() {
        // Python's `str.isalpha()` is false for letter-numbers (`Ⅻ`, Nl).
        assert!(!is_letter('\u{216B}'));
        assert!(is_letter('A'));
        assert!(is_letter('\u{041F}'));
        // Python's `str.isspace()` includes the ASCII separators.
        assert!(is_python_space('\u{1f}'));
        assert!(is_python_space(' '));
        assert!(!is_python_space('a'));
        assert_eq!(trim_python(" \u{1f}x\u{1f} "), "x");
        // Python's `str.splitlines()` breaks on more than LF.
        assert_eq!(
            python_lines("a\u{0b}b\u{2028}c\rd\r\ne"),
            vec!["a", "b", "c", "d", "e"]
        );
        assert_eq!(python_lines("a\n"), vec!["a"]);
        assert!(python_lines("").is_empty());
    }

    #[test]
    fn split_mixed_line_uses_unicode_digit_and_space_rules() {
        // U+0661 (ARABIC-INDIC DIGIT ONE) is a digit for Python too.
        let line = "identifier-\u{0661}, id-2 \u{2014} desc";
        let (keep, rest) = split_mixed_line(line).expect("mixed");
        assert_eq!(keep, "identifier-\u{0661}, id-2 \u{2014} ");
        assert_eq!(rest, "desc");
        // U+001F is whitespace in Python, so the id list is rejected.
        assert!(split_mixed_line("ident\u{1f}ier-1, id-2 \u{2014} desc").is_none());
    }

    #[test]
    fn markdown_structure_tracks_headings_and_items() {
        assert_eq!(markdown_structure("# One\n## Two"), vec!["#", "##"]);
        assert_eq!(
            markdown_structure("- a\n1. b\n> q"),
            vec!["bullet", "number", ">"]
        );
        assert!(markdown_structure("plain").is_empty());
    }

    #[test]
    fn source_language_prefix_skips_auto() {
        assert_eq!(
            with_source_language("Translate.".to_string(), Some(language("uk"))),
            "The source language is Ukrainian. Translate."
        );
        assert_eq!(
            with_source_language("Translate.".to_string(), Some(language("auto"))),
            "Translate."
        );
        assert_eq!(
            with_source_language("Translate.".to_string(), None),
            "Translate."
        );
    }

    #[test]
    fn validation_rejects_replacement_characters_and_empty_output() {
        for raw in ["Hello\u{FFFD}", "   "] {
            assert_eq!(
                validated(raw, "Привіт.", language("en"), false),
                Candidate::Reject
            );
        }
    }

    #[test]
    fn validation_accepts_a_normal_translation() {
        let cleaned = validated("Hello, world.", "Привіт, світе.", language("en"), false);
        assert_eq!(cleaned, Candidate::Accept("Hello, world.".to_string()));
    }

    #[test]
    fn validation_strips_a_preamble() {
        let raw = "Here is the translation: Hello.";
        let cleaned = validated(raw, "Привіт.", language("en"), false);
        assert_eq!(cleaned, Candidate::Accept("Hello.".to_string()));
    }

    #[test]
    fn validation_keeps_line_breaks_when_asked() {
        let cleaned = validated("line one\nline two", "a\nb", language("en"), true);
        assert_eq!(cleaned, Candidate::Accept("line one\nline two".to_string()));
    }

    #[test]
    fn an_odd_answer_gets_exactly_one_more_attempt() {
        let odd = |text: &str| Candidate::Suspicious(text.to_string());
        let mut selector = CandidateSelector::default();
        assert_eq!(selector.offer(Candidate::Reject), None);
        assert_eq!(selector.offer(odd("first")), None);
        // Another wording may fail completely; that says nothing.
        assert_eq!(selector.offer(Candidate::Reject), None);
        assert_eq!(selector.offer(odd("second")).as_deref(), Some("first"));

        let mut selector = CandidateSelector::default();
        assert_eq!(selector.offer(odd("first")), None);
        assert_eq!(
            selector
                .offer(Candidate::Accept("clean".to_string()))
                .as_deref(),
            Some("clean")
        );

        let mut selector = CandidateSelector::default();
        selector.offer(odd("only"));
        assert_eq!(selector.into_suspect().as_deref(), Some("only"));
    }

    fn blocks(text: &str) -> Vec<Block> {
        let (chunks, tables) = translation_chunks(text);
        plan_blocks(&chunks, &tables)
    }

    fn block(chunks: std::ops::Range<usize>, wrapped: bool) -> Block {
        Block { chunks, wrapped }
    }

    #[test]
    fn only_adjacent_plain_lines_share_a_block() {
        assert_eq!(
            blocks("Open the file.\nSave it.\n\nClose it.\n- item\n- item\n**bold** text\nEnd."),
            vec![
                block(0..2, false),
                block(2..3, false),
                block(3..4, false),
                block(4..5, false),
                block(5..6, false),
                block(6..7, false),
            ]
        );
    }

    #[test]
    fn blocks_are_bounded_by_lines_and_characters() {
        let lines = vec!["One short line."; 45].join("\n");
        let sizes: Vec<usize> = blocks(&lines).iter().map(|b| b.chunks.len()).collect();
        assert_eq!(sizes, vec![20, 20, 5]);
        let lines = vec![format!("{}.", "word ".repeat(100)); 7].join("\n");
        assert!(blocks(&lines).iter().all(|b| b.chunks.len() == 1));
        let lines = vec![format!("{}.", "word ".repeat(70)); 9].join("\n");
        assert!(blocks(&lines).iter().all(|b| b.chunks.len() <= 4));
    }

    #[test]
    fn hard_wrapped_prose_is_one_paragraph() {
        let text = "The committee decided on Tuesday that the new library\n\
                    would open in the spring, although the final date is\n\
                    still open.";
        assert_eq!(blocks(text), vec![block(0..3, true)]);
        // Separate short lines, even without punctuation, are not a paragraph.
        assert_eq!(
            blocks("Buy milk\ncall mum\nPay rent"),
            vec![block(0..3, false)]
        );
        assert_eq!(
            blocks("One sentence.\nand another"),
            vec![block(0..2, false)]
        );
    }

    #[test]
    fn rewrapping_keeps_the_line_count_and_every_word() {
        let (source, _) = translation_chunks(
            "The committee decided on Tuesday that the new library\n\
             would open in the spring, although the final date is\n\
             still open.",
        );
        let text = "Комітет вирішив у вівторок, що нова бібліотека відкриється \
                    навесні, хоча остаточної дати ще немає.";
        let lines = rewrap(text, &source).expect("lines");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines.join(" "), text);
        let widths: Vec<usize> = lines.iter().map(|line| line.chars().count()).collect();
        assert!(
            widths[0] > 30 && widths[1] > 30 && widths[2] < 20,
            "{widths:?}"
        );

        assert!(rewrap("Two words", &source).is_none());
        let chinese = rewrap("委员会周二决定新图书馆将于春季开放", &source).expect("lines");
        assert_eq!(chinese.len(), 3);
        assert_eq!(chinese.concat(), "委员会周二决定新图书馆将于春季开放");
    }

    /// `StabilityTests.testRewrappingNeverCutsAWordOrAnAddress`.
    #[test]
    fn rewrapping_never_cuts_a_word_or_an_address() {
        let (source, _) = translation_chunks(
            "This is a long line of the source text here\n\
             and another line of it that goes on\nand the last",
        );
        for text in [
            "在新机器上安装工具之前，请先打开 https://example.com/docs/start ，然后使用 GitHub Actions 操作。",
            "これは https://example.com/docs/start についての長い文章です。最後まで読んでください。",
            "กรุณาเปิดหน้าเว็บ https://example.com/docs/start ก่อนติดตั้งเครื่องมือบนเครื่องใหม่",
            "Visual Studio Code",
        ] {
            let lines = rewrap(text, &source).expect("lines");
            assert_eq!(lines.len(), 3);
            assert!(lines.iter().all(|line| !line.is_empty()), "{lines:?}");
            let letters = |text: &str| text.split_whitespace().collect::<String>();
            assert_eq!(letters(&lines.concat()), letters(text));
            for word in text.split(' ').filter(|word| word.is_ascii()) {
                assert!(lines.iter().any(|line| line.contains(word)), "{word}: {lines:?}");
            }
            for line in &lines {
                assert!(!line.starts_with(['。', '\u{0E34}', '\u{0E48}']), "{lines:?}");
            }
        }
    }

    #[test]
    fn only_even_long_lines_are_one_paragraph() {
        for text in [
            // Even, but far too short for a wrapped paragraph.
            "ground black pepper\nextra virgin olive oil\nfresh coriander",
            // The shortest full line is far below the longest one.
            "a line of about forty characters is here\n\
             and another line that is much longer than the first one, by more than a half\nend",
            "name: the long name of a person who works\n\
             city: the long name of a city by the sea\njob: none",
        ] {
            assert!(blocks(text).iter().all(|block| !block.wrapped), "{text}");
        }
    }
}
