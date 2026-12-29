use std::path::Path;

use crate::pipeline::PostProcessor;

#[derive(Clone)]
pub struct ReplacementRule {
    pub trigger: String,
    pub replacement: String,
}

#[derive(Clone, Copy, Debug)]
pub struct CleanupOptions {
    pub strip_fillers: bool,
    pub collapse_stutters: bool,
    pub strip_tags: bool,
}

impl Default for CleanupOptions {
    fn default() -> Self {
        Self {
            strip_fillers: true,
            collapse_stutters: true,
            strip_tags: true,
        }
    }
}

/// Deterministic Stage 5A offline rule engine (< 2 ms):
/// strips tags/fillers, collapses stutters, applies custom dictionary/snippets, and formats punctuation.
pub struct RulePostProcessor {
    rules: Vec<ReplacementRule>,
    opts: CleanupOptions,
}

impl RulePostProcessor {
    pub fn from_default_config() -> Self {
        Self::from_options(CleanupOptions::default())
    }

    pub fn from_options(opts: CleanupOptions) -> Self {
        let mut rules = Vec::new();
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let dir = Path::new(&local_app).join("Crabb");
            for file in ["dictionary.txt", "snippets.txt"] {
                let path = dir.join(file);
                if let Ok(contents) = std::fs::read_to_string(&path) {
                    rules.extend(parse_replacement_rules(&contents));
                }
            }
        }
        Self { rules, opts }
    }

    #[allow(dead_code)]
    pub fn with_rules(rules: Vec<ReplacementRule>) -> Self {
        Self {
            rules,
            opts: CleanupOptions::default(),
        }
    }
}

impl PostProcessor for RulePostProcessor {
    fn process(&self, raw: &str) -> String {
        clean_transcript_with_opts(raw, &self.rules, self.opts)
    }
}

pub fn parse_replacement_rules(text: &str) -> Vec<ReplacementRule> {
    let mut rules = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((lhs, rhs)) = trimmed.split_once("=>") {
            let trigger = lhs.trim();
            let replacement = rhs.trim();
            if !trigger.is_empty() {
                rules.push(ReplacementRule {
                    trigger: trigger.to_string(),
                    replacement: replacement.to_string(),
                });
            }
        }
    }
    // Longest triggers first so multi-word voice snippets win over single words
    rules.sort_by(|a, b| b.trigger.len().cmp(&a.trigger.len()));
    rules
}

#[allow(dead_code)]
pub fn clean_transcript(raw: &str) -> String {
    clean_transcript_with_rules(raw, &[])
}

pub fn clean_transcript_with_rules(raw: &str, rules: &[ReplacementRule]) -> String {
    clean_transcript_with_opts(raw, rules, CleanupOptions::default())
}

pub fn clean_transcript_with_opts(
    raw: &str,
    rules: &[ReplacementRule],
    opts: CleanupOptions,
) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let stripped = if opts.strip_tags {
        strip_whisper_tags(&normalized)
    } else {
        normalized
    };
    let no_fillers = if opts.strip_fillers {
        remove_fillers(&stripped)
    } else {
        stripped
    };
    let no_stutters = if opts.collapse_stutters {
        collapse_stutters(&no_fillers)
    } else {
        no_fillers
    };
    let expanded = apply_replacement_rules(&no_stutters, rules);
    let tidy = fix_punctuation_and_spaces(&expanded);

    let trimmed = tidy.trim().trim_start_matches([',', ';', ':']).trim();
    if trimmed.is_empty() || (opts.strip_tags && is_known_silence_hallucination(trimmed)) {
        return String::new();
    }

    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut result = String::with_capacity(trimmed.len());
    for c in first.to_uppercase() {
        result.push(c);
    }
    result.push_str(chars.as_str());
    result
}

fn is_known_silence_hallucination(s: &str) -> bool {
    let norm = s
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase();
    matches!(
        norm.as_str(),
        "thank you for watching"
            | "thanks for watching"
            | "please subscribe"
            | "thank you very much for watching"
            | "subtitles by the amara.org community"
    )
}

fn is_whisper_paren_noise(lower: &str) -> bool {
    let inner = lower
        .trim_start_matches('(')
        .trim_end_matches(')')
        .trim();
    const NOISE_KEYWORDS: &[&str] = &[
        "music",
        "applause",
        "laughter",
        "laugh",
        "silence",
        "inaudible",
        "cough",
        "sigh",
        "breath",
        "panting",
        "groan",
        "noise",
        "static",
        "buzz",
        "click",
        "beep",
        "bell",
        "chime",
        "footstep",
        "wind",
        "rain",
        "thunder",
        "foreign",
        "unintelligible",
        "snort",
        "gasp",
        "yawn",
        "sniff",
        "hum",
        "throat",
        "cheering",
        "clapping",
        "snicker",
        "chuckle",
        "whisper",
        "crying",
        "sob",
        "scream",
        "blank_audio",
    ];
    NOISE_KEYWORDS.iter().any(|kw| inner.contains(kw))
}

fn strip_whisper_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut bracket_depth = 0usize;
    let mut paren_buf = String::new();
    let mut in_paren = false;
    let mut star_buf = String::new();
    let mut in_star = false;

    for ch in input.chars() {
        if ch == '♪' {
            continue;
        }
        if ch == '[' {
            bracket_depth += 1;
            continue;
        }
        if ch == ']' && bracket_depth > 0 {
            bracket_depth -= 1;
            continue;
        }
        if bracket_depth > 0 {
            continue;
        }

        if ch == '(' && !in_star {
            in_paren = true;
            paren_buf.clear();
            paren_buf.push(ch);
            continue;
        }
        if in_paren {
            paren_buf.push(ch);
            if ch == ')' {
                in_paren = false;
                let lower = paren_buf.to_ascii_lowercase();
                if !is_whisper_paren_noise(&lower) {
                    out.push_str(&paren_buf);
                }
                paren_buf.clear();
            }
            continue;
        }

        if ch == '*' {
            if in_star {
                in_star = false;
                star_buf.push(ch);
                let lower = star_buf.to_ascii_lowercase();
                let inner = lower.trim_matches('*').trim();
                if !is_whisper_paren_noise(inner) {
                    out.push_str(&star_buf);
                }
                star_buf.clear();
            } else {
                in_star = true;
                star_buf.clear();
                star_buf.push(ch);
            }
            continue;
        }
        if in_star {
            star_buf.push(ch);
            continue;
        }

        out.push(ch);
    }

    if in_paren {
        out.push_str(&paren_buf);
    }
    if in_star {
        out.push_str(&star_buf);
    }
    out
}

fn remove_fillers(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let at_word_start = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if at_word_start {
            if let Some(skip_len) = match_filler(&input[i..]) {
                i += skip_len;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn match_filler(s: &str) -> Option<usize> {
    let lower_bytes = s.as_bytes();
    let check_repeat = |prefix: &[u8], repeat_byte: u8| -> Option<usize> {
        if !lower_bytes
            .get(..prefix.len())
            .is_some_and(|sl| sl.eq_ignore_ascii_case(prefix))
        {
            return None;
        }
        let mut idx = prefix.len();
        while idx < lower_bytes.len() && lower_bytes[idx].eq_ignore_ascii_case(&repeat_byte) {
            idx += 1;
        }
        if idx < lower_bytes.len() && lower_bytes[idx].is_ascii_alphanumeric() {
            return None;
        }
        while idx < lower_bytes.len() && matches!(lower_bytes[idx], b',' | b'.' | b';' | b':') {
            idx += 1;
        }
        Some(idx)
    };

    check_repeat(b"um", b'm')
        .or_else(|| check_repeat(b"uh", b'h'))
        .or_else(|| check_repeat(b"er", b'r'))
        .or_else(|| check_repeat(b"ah", b'h'))
        .or_else(|| check_repeat(b"hmm", b'm'))
}

/// Collapses accidental immediate word stutters ("I I want" -> "I want", "the, the build" -> "the build").
fn collapse_stutters(input: &str) -> String {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    if tokens.len() < 2 {
        return input.to_string();
    }

    let norm_word = |t: &str| -> String {
        t.trim_matches(|c: char| !c.is_alphanumeric())
            .to_ascii_lowercase()
    };

    let mut out: Vec<&str> = Vec::with_capacity(tokens.len());
    for tok in tokens {
        let cur = norm_word(tok);
        if !cur.is_empty() && !matches!(cur.as_str(), "had" | "that") {
            if let Some(prev_tok) = out.last() {
                let prev = norm_word(prev_tok);
                let prev_has_sentence_end = prev_tok.ends_with(['.', '!', '?']);
                if cur == prev && !prev_has_sentence_end {
                    out.pop();
                    out.push(tok);
                    continue;
                }
            }
        }
        out.push(tok);
    }
    out.join(" ")
}

fn apply_replacement_rules(input: &str, rules: &[ReplacementRule]) -> String {
    if rules.is_empty() {
        return input.to_string();
    }
    let mut text = input.to_string();
    for rule in rules {
        text = replace_word_case_insensitive(&text, &rule.trigger, &rule.replacement);
    }
    text
}

fn replace_word_case_insensitive(text: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return text.to_string();
    }
    let lower_text = text.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;

    while let Some(rel) = lower_text[pos..].find(&lower_needle) {
        let start = pos + rel;
        let end = start + lower_needle.len();
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            out.push_str(&text[pos..start]);
            out.push_str(replacement);
            pos = end;
        } else {
            out.push_str(&text[pos..start + 1]);
            pos = start + 1;
        }
    }
    out.push_str(&text[pos..]);
    out
}

fn fix_punctuation_and_spaces(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;

    for ch in input.chars() {
        let is_ws = ch == ' ' || ch == '\t' || ch == '\n';
        if is_ws {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }

        if matches!(ch, ',' | '.' | '!' | '?' | ';' | ':') {
            if prev_space && out.ends_with(' ') {
                out.pop();
            }
            if ch == ',' && (out.is_empty() || out.ends_with([',', '.', '!', '?'])) {
                continue;
            }
            out.push(ch);
            prev_space = false;
            continue;
        }

        out.push(ch);
        prev_space = false;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::{
        clean_transcript, parse_replacement_rules, PostProcessor, RulePostProcessor,
    };

    #[test]
    fn cleans_fillers_and_spacing() {
        assert_eq!(
            clean_transcript("um hello   world , this is crabb"),
            "Hello world, this is crabb"
        );
    }

    #[test]
    fn strips_whisper_blank_audio_and_noise() {
        assert_eq!(clean_transcript(" [BLANK_AUDIO]  (music) "), "");
        assert_eq!(
            clean_transcript(" [INAUDIBLE] uh send the build"),
            "Send the build"
        );
        assert_eq!(
            clean_transcript("(keyboard clicking) *sighs* ♪ open the file ♪"),
            "Open the file"
        );
    }

    #[test]
    fn preserves_words_containing_um_or_er() {
        assert_eq!(
            clean_transcript("umbrella error hmm, okay."),
            "Umbrella error okay."
        );
    }

    #[test]
    fn collapses_stutters_and_applies_custom_dictionary() {
        assert_eq!(
            clean_transcript("I I want the, the build ah ready"),
            "I want the build ready"
        );
        let rules = parse_replacement_rules("my github => https://github.com/crabb\ncrab => Crabb");
        let pp = RulePostProcessor::with_rules(rules);
        assert_eq!(
            pp.process("open my github for crab"),
            "Open https://github.com/crabb for Crabb"
        );
    }
}
