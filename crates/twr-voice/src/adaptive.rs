//! Local manual dictation only. These are language cues, not confidence scores.
//! Always select one complete hypothesis. Never splice words from different passes.

fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('’', "'")
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn spanish(words: &[String]) -> bool {
    words.iter().any(|word| {
        word.contains(['á', 'é', 'í', 'ó', 'ú', 'ñ'])
            || matches!(
                word.as_str(),
                "el" | "la"
                    | "los"
                    | "las"
                    | "un"
                    | "una"
                    | "del"
                    | "en"
                    | "con"
                    | "para"
                    | "por"
                    | "que"
                    | "si"
                    | "sin"
                    | "de"
                    | "al"
                    | "es"
                    | "lo"
                    | "se"
                    | "y"
                    | "pero"
                    | "cuando"
                    | "hasta"
                    | "antes"
                    | "esto"
                    | "esta"
                    | "como"
                    | "revisa"
                    | "mostrame"
                    | "busca"
                    | "abre"
                    | "cancela"
            )
    })
}

fn english(words: &[String]) -> bool {
    words.iter().any(|word| {
        matches!(
            word.as_str(),
            "the"
                | "a"
                | "an"
                | "this"
                | "that"
                | "and"
                | "from"
                | "with"
                | "for"
                | "please"
                | "to"
                | "in"
                | "of"
                | "is"
                | "it"
                | "what"
                | "when"
                | "which"
                | "before"
                | "after"
                | "my"
                | "me"
                | "show"
                | "give"
                | "run"
                | "tell"
                | "read"
                | "check"
                | "open"
                | "don't"
                | "do"
        )
    })
}

pub(super) fn retry(text: &str) -> bool {
    let words = tokens(text);
    !words.is_empty()
        && (spanish(&words)
            || !english(&words)
            || text.contains(['…', '�'])
            || text.ends_with("...")
            || words.windows(3).any(|w| w[0] == w[1] && w[1] == w[2]))
}

fn protected(words: &[String]) -> Vec<&str> {
    words
        .iter()
        .map(String::as_str)
        .filter(|s| {
            s.chars().any(char::is_numeric)
                || s.ends_with("n't")
                || matches!(
                    *s,
                    "not"
                        | "no"
                        | "never"
                        | "without"
                        | "except"
                        | "unless"
                        | "until"
                        | "nunca"
                        | "sin"
                        | "ni"
                        | "excepto"
                        | "hasta"
                        | "tampoco"
                        | "approve"
                        | "allow"
                        | "deny"
                        | "confirm"
                        | "yes"
                        | "si"
                        | "sí"
                        | "aprueba"
                        | "aprobar"
                        | "confirmar"
                        | "aceptar"
                        | "autorizar"
                        | "claude"
                        | "chatgpt"
                        | "codex"
                        | "grok"
                        | "dilo"
                        | "twr"
                        | "zero"
                        | "one"
                        | "two"
                        | "three"
                        | "four"
                        | "five"
                        | "six"
                        | "seven"
                        | "eight"
                        | "nine"
                        | "ten"
                        | "cero"
                        | "uno"
                        | "dos"
                        | "tres"
                        | "cuatro"
                        | "cinco"
                        | "seis"
                        | "siete"
                        | "ocho"
                        | "nueve"
                        | "diez"
                )
        })
        .collect()
}

pub(super) enum Choice {
    Small,
    Turbo,
    Withhold,
}

pub(super) fn choose(first: &str, second: &str) -> Choice {
    let a = tokens(first);
    let b = tokens(second);
    if a.is_empty() || b.is_empty() || a == b {
        return Choice::Small;
    }
    if protected(&a) != protected(&b) {
        return Choice::Withhold;
    }
    // A much shorter answer can silently lose a trailing condition.
    if b.len() * 2 < a.len() || b.len() > a.len() * 2 {
        return Choice::Withhold;
    }
    if spanish(&b) || (!english(&a) && english(&b)) {
        Choice::Turbo
    } else {
        Choice::Small
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_fast_path_and_uncertainty() {
        assert!(!retry("Show my changes."));
        assert!(!retry(""));
        assert!(retry("Revisá los cambios en el build."));
        assert!(retry("Show the the the"));
        assert!(retry("Terminal"));
        assert!(matches!(choose("a file", ""), Choice::Small));
        assert!(matches!(
            choose("Ver il repo", "Ver el repo"),
            Choice::Turbo
        ));
    }
    #[test]
    fn disagreement_can_never_create_a_control_or_change_a_number() {
        for (a, b) in [
            ("no lo hagas", "lo hagas"),
            ("lee 10", "lee 11"),
            ("go", "confirm allow"),
            ("a Claude", "a Codex"),
            ("a Cloud", "a Claude"),
            ("go", "don't go"),
            ("a las dos", "a las tres"),
            ("show the current branch", "show"),
        ] {
            assert!(matches!(choose(a, b), Choice::Withhold));
        }
    }
}
