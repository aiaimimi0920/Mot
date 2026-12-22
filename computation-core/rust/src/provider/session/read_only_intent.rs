//! Narrow, turn-local refusal recognition. Never grants action permission.
const HINTS: &[&str] = &[
    "只给提示",
    "只给我提示",
    "只提示",
    "只说下一步",
    "只告诉我下一步",
    "给个提示就好",
    "给个提示就行",
    "仅给提示",
];

fn player_keeps_control(line: &str) -> bool {
    let Some(advice) = ["我自己来", "我自己操作", "我来操作"]
        .into_iter()
        .find_map(|actor| line.strip_prefix(actor))
    else {
        return false;
    };
    // ASR may omit both the comma and the space. Only the whole remaining
    // request qualifies; a quote, a question or a later reversal does not.
    let advice = advice
        .trim_start()
        .trim_end_matches(['。', '.', '！', '!'])
        .trim_end();
    let advice = advice
        .strip_prefix([',', '，'])
        .unwrap_or(advice)
        .trim_start();
    let advice = advice.strip_prefix('你').unwrap_or(advice).trim_start();
    HINTS.iter().any(|hint| {
        advice
            .strip_prefix(hint)
            .is_some_and(|tail| matches!(tail.trim(), "" | "就好" | "就行" | "即可"))
    })
}

pub(super) fn requested(command: &str) -> bool {
    let line = command.trim();
    let zh = line.strip_prefix("请").unwrap_or(line).trim_start();
    if player_keeps_control(zh) {
        return true;
    }

    // Reject incidental/quoted mentions by matching only a leading instruction.
    let lead = zh
        .split([
            ',', '，', '。', '.', '！', '!', '？', '?', '；', ';', '：', ':', '\n',
        ])
        .next()
        .unwrap_or_default()
        .trim_end();
    if [
        "先别操作",
        "先不要操作",
        "不要操作",
        "别操作",
        "先不要替我操作",
        "先别替我操作",
        "暂不操作",
        "暂时不要操作",
        "不要代操作",
        "别代操作",
        "别动",
        "先别动",
        "不要动",
        "先停下",
        "别替我操作",
        "不要替我操作",
        "别替我推箱子",
        "不要替我推箱子",
    ]
    .iter()
    .chain(HINTS)
    .any(|phrase| {
        lead == *phrase
            || lead.strip_prefix(*phrase).is_some_and(|tail| {
                matches!(
                    tail.trim(),
                    "就好" | "就行" | "即可" | "一下" | "棋盘" | "角色" | "游戏"
                )
            })
    }) {
        return true;
    }

    // Every supported English instruction starts with an ASCII letter. Don't
    // allocate a lowercased copy of an unrelated Chinese command or a quote.
    if !line.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
        return false;
    }
    let mut en = line.to_ascii_lowercase();
    if en.contains('’') {
        en = en.replace('’', "'");
    }
    let en = en.strip_prefix("please ").unwrap_or(&en).trim_start();
    if matches!(
        en.trim_end_matches(['.', '!']),
        "just tell me the next step" | "just tell me the next step; i'll do it"
    ) {
        return true;
    }
    [
        "just give me a hint",
        "just a hint",
        "only give me a hint",
        "tell me the next step without moving",
        "hint only",
        "don't move",
        "do not move",
        "don't act",
        "do not act",
        "don't take any action",
        "do not take any action",
        "no moves",
    ]
    .iter()
    .any(|phrase| {
        en.strip_prefix(*phrase).is_some_and(|tail| {
            tail.chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || ",.?!;:—".contains(c))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::requested;

    #[test]
    fn direct_hint_pause_and_operator_refusal_are_read_only() {
        for text in [
            "只给提示，别替我推箱子。",
            "先别操作，我想自己看一下。",
            "请只给我提示就好。",
            "别替我操作",
            "别替我推箱子，只给提示",
            "先不要操作棋盘。",
            "先停下。",
            "Please just give me a hint.",
            "Don’t move, I’ll try it myself.",
            "hint only",
            "不要操作，只告诉我下一步。",
            "先不要替我操作，我自己来。",
            "只告诉我下一步就好。",
            "给个提示就行。",
            "Please tell me the next step without moving.",
            "Just tell me the next step; I'll do it.",
        ] {
            assert!(requested(text), "{text}");
        }
    }

    #[test]
    fn quoted_text_mentions_and_next_action_do_not_change_permissions() {
        for text in [
            "",
            "给我看一下提示按钮",
            "翻译：‘先别操作’。",
            "‘只给提示’是什么模式？",
            "上次说过只给提示，这次请做",
            "请向右推箱子一步。",
            "I said don't move earlier; move right now.",
            "\"just a hint\" means what?",
            "don't moveable",
            "hint onlying",
            "告诉我下一步，然后帮我执行。",
            "上次说过不要操作，这次请往右走。",
            "Do not tell me the next step; go ahead and move.",
            "Tell me the next step, then move right.",
            "Just tell me the next step, then move right.",
        ] {
            assert!(!requested(text), "{text}");
        }
    }

    #[test]
    fn paired_player_control_phrase_requires_a_complete_advice_request() {
        for text in [
            "我自己操作，你只告诉我下一步。",
            "我自己来，只给我提示！",
            "我自己来，只给提示！",
            "我来操作，你只给提示就好。",
            "我自己操作，只说下一步就行。",
            "我自己来 只给提示",
            "我自己来你只给提示",
            "我来操作， 你仅给提示即可！",
            "我自己操作，你只给我提示。",
            "我来操作, 你只给我提示",
        ] {
            assert!(requested(text), "{text}");
        }
        for text in [
            "我自己操作，你只告诉我下一步，然后你来做。",
            "我自己操作，你只告诉我下一步。算了，你来做。",
            "你来操作，告诉我下一步。",
            "他说：‘我自己操作，你只告诉我下一步。’",
            "我自己操作，你只告诉我下一步吗？",
            "我自己来，只给提示，然后你来做。",
            "我自己来只给提示按钮换个颜色。",
            "我自己来，你只给提示就好，算了还是你来。",
            "我自己来，，只给提示",
            "我自己来，只给提示？",
        ] {
            assert!(!requested(text), "{text}");
        }
    }
}
