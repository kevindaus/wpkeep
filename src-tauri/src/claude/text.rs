//! Makes text from sites harmless to show to Claude.

/// Longer names are cut. A plugin's name needs less, and hidden instructions
/// need more.
const LONGEST: usize = 100;

/// One line of visible text.
pub fn plain(text: &str) -> String {
    let visible = text.chars().filter(|c| !is_hidden(*c));
    let mut plain = String::new();
    let mut length = 0;
    for word in visible.collect::<String>().split_whitespace() {
        for c in (length > 0).then_some(' ').into_iter().chain(word.chars()) {
            if length == LONGEST {
                plain.push('…');
                return plain;
            }
            plain.push(c);
            length += 1;
        }
    }
    plain
}

/// A person wouldn't notice these, but Claude would read them.
fn is_hidden(c: char) -> bool {
    (c.is_control() && !c.is_whitespace())
        || matches!(
            u32::from(c),
            0xAD
                | 0x034F
                | 0x061C
                | 0x115F..=0x1160
                | 0x17B4..=0x17B5
                | 0x180B..=0x180F
                | 0x200B..=0x200F
                | 0x202A..=0x202E
                | 0x2060..=0x206F
                | 0x3164
                | 0xFE00..=0xFE0F
                | 0xFEFF
                | 0xFFA0
                | 0xFFF0..=0xFFFB
                | 0x1BCA0..=0x1BCA3
                | 0x1D173..=0x1D17A
                | 0xE0000..=0xE0FFF
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_and_long_text_is_removed() {
        assert_eq!(plain("  Contact\n\tForm 7 "), "Contact Form 7");
        assert_eq!(plain("Größe 日本語 🎉"), "Größe 日本語 🎉");
        assert_eq!(plain("A\u{200b}\u{202e}\u{e0041}\u{7}B"), "AB");
        let long = plain(&"ab ".repeat(200));
        assert_eq!(long.chars().count(), LONGEST + 1);
        assert!(long.ends_with('…'));
    }
}
