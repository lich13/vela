//! What the gateway tells an agent is English: its own words, checked as they
//! are compiled, and what a provider said of a failure in another script,
//! said again in a sentence of the same class. The words as they came stay
//! in the gateway's log and on its pages.
use std::borrow::Cow;

/// Words of the gateway's own that an agent may be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct English(Cow<'static, str>);
impl English {
    /// Checked as it is compiled, through `english!`.
    pub(super) const fn new(text: &'static str) -> Self {
        assert!(!text.is_empty() && text.is_ascii(), "not English");
        Self(Cow::Borrowed(text))
    }
    /// The words with `{}` in them made `value`, or `without` where the value
    /// is not in the Latin script itself, as a provider's name may not be.
    pub(super) fn with(self, value: &str, without: Self) -> Self {
        if foreign(value) {
            without
        } else {
            Self(Cow::Owned(self.0.replace("{}", value)))
        }
    }
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}
/// The gateway's own words for an agent: a text that is no plain English does
/// not compile.
macro_rules! english {
    ($text:literal) => {
        const { $crate::gateway::english::English::new($text) }
    };
}
pub(super) use english;

/// A letter of a script other than Latin. The signs of mathematics, units and
/// lists that Unicode counts as letters are none.
fn foreign_letter(c: char) -> bool {
    !c.is_ascii()
        && c.is_alphabetic()
        && !matches!(
            c as u32,
            // Latin, its phonetic letters and modifiers.
            0xaa..=0x2ff
                | 0x1d00..=0x1dbf
                | 0x1e00..=0x1eff
                | 0x2071..=0x209c
                | 0x2c60..=0x2c7f
                | 0xa720..=0xa7ff
                | 0xab30..=0xab6f
                | 0xfb00..=0xfb06
                | 0xff21..=0xff5a
                // Letter-like signs, Roman numerals, letters in circles and
                // squares, and those of mathematics.
                | 0x2100..=0x2188
                | 0x24b6..=0x24e9
                | 0x1d400..=0x1d7ff
                | 0x1f130..=0x1f189
        )
}
/// A Greek letter: alone it is a sign, as in "μs" or "Δ", and beside another
/// a word.
fn greek(c: char) -> bool {
    matches!(c as u32, 0x370..=0x3ff | 0x1f00..=0x1fff)
}
/// Whether `text` holds letters of another script than Latin, written out or
/// as JSON's `\u` escapes, which a text that quotes JSON may hold.
pub(super) fn foreign(text: &str) -> bool {
    if text.is_ascii() && !text.contains("\\u") {
        return false;
    }
    let mut before = false;
    let mut letters = Unescaped { text };
    letters.any(|c| {
        let greek = greek(c);
        let beside = std::mem::replace(&mut before, greek);
        if greek {
            beside && c.is_alphabetic()
        } else {
            foreign_letter(c)
        }
    })
}
/// The characters of a text, each `\u` escape as the character it stands for.
struct Unescaped<'a> {
    text: &'a str,
}
impl Unescaped<'_> {
    /// The unit of UTF-16 an escape at the start of `text` is.
    fn unit(text: &str) -> Option<u32> {
        let digits = text.strip_prefix("\\u")?.get(..4)?;
        digits
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
            .then(|| u32::from_str_radix(digits, 16).ok())
            .flatten()
    }
}
impl Iterator for Unescaped<'_> {
    type Item = char;
    fn next(&mut self) -> Option<char> {
        if let Some(unit) = Self::unit(self.text) {
            self.text = &self.text[6..];
            let low = Self::unit(self.text).filter(|low| (0xdc00..0xe000).contains(low));
            let code = match low {
                Some(low) if (0xd800..0xdc00).contains(&unit) => {
                    self.text = &self.text[6..];
                    0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00)
                }
                _ => unit,
            };
            return Some(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        let c = self.text.chars().next()?;
        self.text = &self.text[c.len_utf8()..];
        Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_of_another_script_are_told_from_signs_and_accents() {
        for text in [
            "余额不足",
            "limit reached 额度",
            "エラー",
            "ー",
            "오류",
            "Ошибка сервера",
            "σφάλμα",
            "خطأ",
            "ข้อผิดพลาด",
            r"{\u4f59\u989d}",
            r"\uD842\uDFB7",
            "𠮷",
        ] {
            assert!(foreign(text), "{text}");
        }
        for text in [
            "",
            "rate limit reached",
            "It’s “over” — wait… · 3 × 4 ≥ 5",
            "déjà vu, Übergröße, señor, ı, ß, ﬁ",
            "12 μs, Δ 3, π r²",
            "ℹ️ 🚫 ① Ⅳ ㎡ 𝑥",
            r"\u2014 \ud83d\ude00 C:\users",
            "，。！？：",
        ] {
            assert!(!foreign(text), "{text}");
        }
    }

    #[test]
    fn a_name_in_another_script_is_left_out_of_what_is_told() {
        let told = |name| {
            english!("The list of {} could not be read.")
                .with(name, english!("A provider's list could not be read."))
        };
        assert_eq!(
            told("Relay-1").as_str(),
            "The list of Relay-1 could not be read."
        );
        assert_eq!(
            told("中转站").as_str(),
            "A provider's list could not be read."
        );
    }
}
