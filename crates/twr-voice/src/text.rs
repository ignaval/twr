//! What a recognizer's output becomes: the text of one message.

/// The longest transcript kept, in bytes: two minutes of speech is well under it.
pub const MAX_BYTES: usize = 8 * 1024;

/// `raw` (a recognizer's stdout) as one line of text: whisper's markers for what is no speech
/// (`[BLANK_AUDIO]`, `(silence)`, `[Music]`, `*coughs*`) dropped, control characters and runs
/// of whitespace made single spaces, at most [`MAX_BYTES`]. Empty: nothing was said.
pub fn clean(raw: &str) -> String {
    let mut out = String::new();
    // Only known, standalone sound tags. A recognizer can emit literal code,
    // including indices, function arguments and unbalanced delimiters.
    let mut chars = raw.char_indices();
    let mut boundary = true;
    while let Some((i, c)) = chars.next() {
        if boundary && matches!(c, '[' | '(' | '*') {
            let close = match c {
                '[' => ']',
                '(' => ')',
                _ => '*',
            };
            let rest = &raw[i + 1..];
            if let Some(end) = rest.chars().take(24).position(|ch| ch == close) {
                let tag: String = rest.chars().take(end).collect();
                if matches!(
                    tag.trim().to_ascii_lowercase().as_str(),
                    "blank_audio"
                        | "silence"
                        | "music"
                        | "inaudible"
                        | "noise"
                        | "applause"
                        | "laughter"
                        | "cough"
                        | "coughs"
                        | "breathing"
                        | "background noise"
                ) {
                    chars.nth(end);
                    continue;
                }
            }
        }
        boundary = c.is_control() || c.is_whitespace();
        if boundary {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    let mut out = out.trim().to_string();
    if out.len() > MAX_BYTES {
        let mut end = MAX_BYTES;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    // Nothing but punctuation ("." for a breath) is nothing said.
    if !out.chars().any(char::is_alphanumeric) {
        out.clear();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_and_breaks_go() {
        assert_eq!(
            clean(" Check the api thread.\n And the docs.\n"),
            "Check the api thread. And the docs."
        );
        assert_eq!(clean("[BLANK_AUDIO]\n"), "");
        assert_eq!(clean(" (silence) "), "");
        assert_eq!(clean("*music*"), "");
        assert_eq!(clean(" . "), "");
        assert_eq!(
            clean("Stop [inaudible] the api worker"),
            "Stop the api worker"
        );
        assert_eq!(clean("a\u{7}b\tc"), "a b c");
    }

    #[test]
    fn code_survives_sound_tags() {
        assert_eq!(
            clean("[Music] run(test) items[0] (silence) *coughs*"),
            "run(test) items[0]"
        );
        assert_eq!(
            clean("a[noise] b(silence) [unclosed"),
            "a[noise] b(silence) [unclosed"
        );
        assert_eq!(clean("*main*"), "*main*");
        assert_eq!(clean("*"), "");
    }

    #[test]
    fn a_long_transcript_is_cut_on_a_character() {
        let long = "é".repeat(MAX_BYTES);
        let c = clean(&long);
        assert!(c.len() <= MAX_BYTES);
        assert!(c.chars().all(|ch| ch == 'é'));
    }
}
