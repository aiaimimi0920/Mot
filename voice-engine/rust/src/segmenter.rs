//! Clause/pause utterance segmenter, speech-safe text sanitizer, TTS clause splitter,
//! and speaker-echo text fingerprint filter.
//! Ported and extended from `Neuro\Talk\crates\talk-runtime\src\segmenter.rs`.

use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmenterConfig {
    pub punctuation_pause_ms: u64,
    pub soft_pause_ms: u64,
    pub min_soft_chars: usize,
    pub max_segment_ms: u64,
    pub max_pending_chars: usize,
}

impl Default for SegmenterConfig {
    fn default() -> Self {
        Self {
            punctuation_pause_ms: 340,
            soft_pause_ms: 560,
            min_soft_chars: 2,
            max_segment_ms: 12_000,
            max_pending_chars: 96,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentReadiness {
    Hold,
    PunctuationPause,
    ClausePause,
    SoftPause,
    MaxDuration,
    MaxLength,
}

pub fn evaluate_segment_readiness(
    text: &str,
    silence_ms: u64,
    segment_elapsed_ms: u64,
    config: &SegmenterConfig,
) -> SegmentReadiness {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return SegmentReadiness::Hold;
    }

    let char_count = trimmed.chars().count();
    let last_char = trimmed.chars().next_back();
    if last_char.is_some_and(is_sentence_punctuation) && silence_ms >= config.punctuation_pause_ms {
        return SegmentReadiness::PunctuationPause;
    }
    if last_char.is_some_and(is_clause_punctuation)
        && char_count >= config.min_soft_chars
        && silence_ms >= config.soft_pause_ms
    {
        return SegmentReadiness::ClausePause;
    }
    if char_count >= config.min_soft_chars && silence_ms >= config.soft_pause_ms {
        return SegmentReadiness::SoftPause;
    }
    if segment_elapsed_ms >= config.max_segment_ms {
        return SegmentReadiness::MaxDuration;
    }
    if char_count >= config.max_pending_chars {
        return SegmentReadiness::MaxLength;
    }

    SegmentReadiness::Hold
}

pub fn is_sentence_punctuation(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？' | '.' | '!' | '?' | '…')
}

pub fn is_clause_punctuation(ch: char) -> bool {
    matches!(ch, '，' | '；' | '：' | '、' | ',' | ';' | ':')
}

/// Cleans visual HUD / markdown / emoji markers from companion replies so TTS reads
/// pure, natural spoken language without reading symbols like "闪电" or brackets aloud.
pub fn sanitize_for_speech(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Skip pure reflex indicator symbols (e.g. "⚡" or "...")
    let mut out = String::with_capacity(trimmed.len());
    let mut prev_space = false;
    let mut has_spoken = false;
    for ch in trimmed.chars() {
        if matches!(
            ch,
            '⚡' | '🎙'
                | '🔊'
                | '🔇'
                | '▸'
                | '▶'
                | '■'
                | '●'
                | '○'
                | '↺'
                | '`'
                | '*'
                | '_'
                | '#'
        ) {
            continue;
        }
        if ch.is_control() {
            if !prev_space && !out.is_empty() {
                out.push('，');
                prev_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        prev_space = false;
        has_spoken |= ch.is_alphanumeric();
        out.push(ch);
    }
    if !has_spoken {
        return String::new();
    }
    let trim_marker = |ch: char| ch.is_whitespace() || ch == '，';
    let start = out.len() - out.trim_start_matches(trim_marker).len();
    out.truncate(out.trim_end_matches(trim_marker).len());
    if start != 0 {
        out.drain(..start);
    }
    out
}

/// Splits a sanitized spoken reply into natural clauses so the first short clause can
/// synthesize & play with minimal latency while subsequent clauses pipeline behind it.
pub fn split_tts_clauses(raw: &str) -> Vec<String> {
    split_sanitized_tts_clauses(&sanitize_for_speech(raw), false)
}

pub(crate) fn split_sanitized_tts_clauses(
    clean: &str,
    split_short_local_replies: bool,
) -> Vec<String> {
    if clean.is_empty() {
        return Vec::new();
    }
    if clean.chars().nth(36).is_none() {
        if !split_short_local_replies {
            return vec![clean.to_owned()];
        }
        // Start a two-sentence Chinese reply at its first complete sentence.
        // Don't create another playback stream for a tiny fragment or split
        // on commas, abbreviations, decimals, or before a closing quote.
        if let Some((index, ch)) = clean
            .char_indices()
            .find(|&(_, ch)| matches!(ch, '。' | '！' | '？'))
        {
            let (first, rest) = clean.split_at(index + ch.len_utf8());
            let rest = rest.trim_start();
            if first
                .chars()
                .filter(|ch| ch.is_alphanumeric())
                .nth(3)
                .is_some()
                && rest.starts_with(char::is_alphanumeric)
                && rest
                    .chars()
                    .filter(|ch| ch.is_alphanumeric())
                    .nth(7)
                    .is_some()
            {
                return vec![first.to_owned(), rest.to_owned()];
            }
        }
        return vec![clean.to_owned()];
    }

    let mut clauses = Vec::new();
    let mut start = 0;
    let mut cur_len = 0usize;
    for (index, ch) in clean.char_indices() {
        cur_len += 1;
        let break_here = is_sentence_punctuation(ch)
            || (is_clause_punctuation(ch) && cur_len >= 14)
            || cur_len >= 56;
        if break_here {
            let end = index + ch.len_utf8();
            let piece = clean[start..end].trim();
            if piece.chars().any(|c| c.is_alphanumeric()) {
                clauses.push(piece.to_owned());
            }
            start = end;
            cur_len = 0;
        }
    }
    let tail = clean[start..].trim();
    if tail.chars().any(|c| c.is_alphanumeric()) {
        if let Some(last) = clauses.last_mut() {
            if tail.chars().nth(5).is_none() {
                last.push_str(tail);
                return clauses;
            }
        }
        clauses.push(tail.to_owned());
    }
    clauses
}

/// Computes ordered bigram / contiguous-substring similarity `[0.0, 1.0]` of `candidate_asr`
/// against `recent_tts` to conservatively suppress speaker-to-mic echo in Hands-Free mode.
/// Match each occurrence once and in utterance order; short commands pass through.
pub fn echo_overlap_ratio(candidate_asr: &str, recent_tts: &str) -> f32 {
    let mut candidate_inline = ['\0'; ECHO_INLINE_CHARS];
    let cand_chars = normalize_echo_text(candidate_asr, &mut candidate_inline);
    if cand_chars.len() < 3 {
        return 0.0;
    }
    let mut tts_inline = ['\0'; ECHO_INLINE_CHARS];
    let tts_chars = normalize_echo_text(recent_tts, &mut tts_inline);
    if tts_chars.len() < 2 {
        return 0.0;
    }

    // A contiguous match already scores 1.0: the greedy earliest match for
    // each bigram is at or before its position in that contiguous occurrence.
    // A miss must NOT consume the remaining TTS positions.
    let mut next = 0;
    let mut hits = 0;
    if cand_chars.len().saturating_mul(tts_chars.len()) <= 8_192 {
        for pair in cand_chars.windows(2) {
            if let Some(offset) = tts_chars[next..].windows(2).position(|p| p == pair) {
                hits += 1;
                next += offset + 1;
            }
        }
    } else {
        // Avoid quadratic rescans for long unrelated utterances. One flat
        // sorted vector retains all occurrences and their original indices.
        let mut positions: Vec<_> = tts_chars
            .windows(2)
            .enumerate()
            .map(|(index, p)| ([p[0], p[1]], index))
            .collect();
        positions.sort_unstable();
        for pair in cand_chars.windows(2) {
            let key = [pair[0], pair[1]];
            let index = positions.partition_point(|entry| *entry < (key, next));
            if let Some(&(found, position)) = positions.get(index) {
                if found == key {
                    hits += 1;
                    next = position + 1;
                }
            }
        }
    }
    hits as f32 / (cand_chars.len() - 1) as f32
}

const ECHO_INLINE_CHARS: usize = 96;

fn normalize_echo_text<'a>(
    input: &str,
    scratch: &'a mut [char; ECHO_INLINE_CHARS],
) -> Cow<'a, [char]> {
    let mut normalized = input
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase);
    for index in 0..scratch.len() {
        let Some(ch) = normalized.next() else {
            return Cow::Borrowed(&scratch[..index]);
        };
        scratch[index] = ch;
    }
    if let Some(extra) = normalized.next() {
        let mut spilled = Vec::with_capacity(ECHO_INLINE_CHARS * 2);
        spilled.extend_from_slice(scratch);
        spilled.push(extra);
        spilled.extend(normalized);
        Cow::Owned(spilled)
    } else {
        Cow::Borrowed(scratch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_overlap(candidate: &str, tts: &str) -> f32 {
        let normalize = |text: &str| {
            text.chars()
                .filter(|ch| ch.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<Vec<_>>()
        };
        let a = normalize(candidate);
        let b = normalize(tts);
        if a.len() < 3 || b.len() < 2 {
            return 0.0;
        }
        if b.iter()
            .collect::<String>()
            .contains(&a.iter().collect::<String>())
        {
            return 1.0;
        }
        let mut positions = std::collections::HashMap::<_, Vec<usize>>::new();
        for (i, p) in b.windows(2).enumerate() {
            positions.entry([p[0], p[1]]).or_default().push(i);
        }
        let (mut hits, mut next) = (0, 0);
        for p in a.windows(2) {
            if let Some(matches) = positions.get(&[p[0], p[1]]) {
                if let Some(&m) = matches.iter().find(|&&i| i >= next) {
                    hits += 1;
                    next = m + 1;
                }
            }
        }
        hits as f32 / (a.len() - 1) as f32
    }

    #[test]
    fn ordered_overlap_matches_reference_in_inline_and_spill_paths() {
        let alphabet = ['a', 'b', 'É', 'İ', '甲', '乙', 'Z', '🚪', '？', ' '];
        let mut state = 0x1234_5678_u32;
        let mut sample = |len| -> String {
            (0..len)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    alphabet[(state >> 16) as usize % alphabet.len()]
                })
                .collect()
        };
        for (candidate_len, spoken_len) in [(0, 20), (3, 5), (24, 39), (90, 103), (166, 181)] {
            for _ in 0..32 {
                let candidate = sample(candidate_len);
                let spoken = sample(spoken_len);
                assert_eq!(
                    echo_overlap_ratio(&candidate, &spoken),
                    reference_overlap(&candidate, &spoken)
                );
            }
        }
        assert_eq!(echo_overlap_ratio("向右走一步", "好，向上走一步。"), 0.5);
    }

    #[test]
    fn clause_split_preserves_unicode_trim_limits_and_short_tail_merge() {
        assert_eq!(
            sanitize_for_speech(" ， `🎙你好`\n\tworld， "),
            "你好，world"
        );
        let first = "甲".repeat(36);
        assert_eq!(split_tts_clauses(&first), [first.clone()]);
        let later = "é".repeat(16);
        let raw = format!("{first}。  {later}； 嗯");
        assert_eq!(
            split_tts_clauses(&raw),
            [format!("{first}。"), format!("{later}；嗯")]
        );
    }

    #[test]
    fn medium_chinese_reply_starts_at_a_complete_sentence_without_short_fragments() {
        let text = "我看到出口了。你先沿着右边的墙往前走。";
        assert_eq!(
            split_sanitized_tts_clauses(text, true),
            ["我看到出口了。", "你先沿着右边的墙往前走。"]
        );
        assert_eq!(split_tts_clauses(text), [text]);
        for text in [
            "好的。你先沿着右边的墙往前走。",
            "我看到出口了。快走。",
            "我看到出口了，沿着右边的墙往前走。",
            "他说看到出口了！”你先沿着右边的墙往前走。",
            "Keep version 1.2.3 for now.",
        ] {
            assert_eq!(split_sanitized_tts_clauses(text, true), [text]);
        }
    }

    #[test]
    #[ignore = "manual paired release benchmark"]
    fn perf_module_two_echo_and_clauses() {
        let pairs = [
            ("向右走一步", "好，向上走一步。"),
            ("前进三步停下", "收到：前进三步，然后停下。"),
            ("open the left gate", "OK, open the right gate."),
            ("CHECK PLAN 42", "⚡ Check plan 42."),
            (
                "let us turn north now",
                "Let's inspect the room, pick up the key, then turn north. Finished!",
            ),
            (
                "别继续走",
                "⚡ 我先看看周围，然后告诉你下一步该往哪里走；请等我确认之后再继续。",
            ),
            ("été déjà", "Oui : ÉTÉ, déjà !"),
            (
                "No, stop now.",
                "🔊 All right, let's wait for the next turn. Is it clear? OK.",
            ),
        ];
        crate::perf::measure("echo-and-clauses-10000", 5, || {
            for i in 0..10_000 {
                let (candidate, tts) = std::hint::black_box(pairs[i % pairs.len()]);
                std::hint::black_box(echo_overlap_ratio(candidate, tts));
                std::hint::black_box(split_tts_clauses(tts));
            }
        });
    }

    #[test]
    fn sanitizes_reflex_lightning_and_markdown_for_speech() {
        assert_eq!(sanitize_for_speech("⚡"), "");
        assert_eq!(sanitize_for_speech("⚡ ..."), "");
        assert_eq!(
            sanitize_for_speech("⚡ 收到！我先把 `圣光秘药` 取出来，再去破盾！"),
            "收到！我先把 圣光秘药 取出来，再去破盾！"
        );
    }

    #[test]
    fn splits_long_spoken_text_at_natural_clauses() {
        let clauses = split_tts_clauses(
            "我已经查过怪物图鉴了，霜烬奇美拉怕圣光秘药，我现在先从冷仓取药，马上帮你讨伐它！",
        );
        assert!(clauses.len() >= 2, "expected >=2 clauses, got {clauses:?}");
    }

    #[test]
    fn detects_speaker_echo_overlap_vs_distinct_barge_in_command() {
        let tts = "好的，我现在帮你把左边的箱子往上推两格！";
        assert!(echo_overlap_ratio("我现在帮你把箱子往上推两格", tts) >= 0.85);
        assert!(echo_overlap_ratio("停一下，改去右边拉开关", tts) < 0.30);
        // Critical directional follow-up must NEVER be mistaken for echo of prior turn!
        assert!(echo_overlap_ratio("向右走一步", "好，向上走一步。") < 0.60);
    }

    #[test]
    fn echo_similarity_does_not_reuse_or_reorder_spoken_bigrams() {
        assert!(echo_overlap_ratio("乙甲乙甲乙甲乙", "甲乙甲") < 0.5);
        assert!(echo_overlap_ratio("cabcab", "abcabc") < 0.85);
        assert_eq!(echo_overlap_ratio("停下", "请停下"), 0.0);
    }
}
