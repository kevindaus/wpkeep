//! The key that protects backups, in a form that people can write down.

use sha2::{Digest, Sha256};
use wpkeep_core::contracts::SecretBytes;

use crate::encryption::random_key;

const SECRET_LENGTH: usize = 16;
/// Letters and digits that are hard to confuse. It has no I, L, O or U.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// 128 bits of secret and 12 bits that show a typing mistake.
const LENGTH: usize = 28;
const GROUP: usize = 4;

pub(crate) type KeyId = [u8; 8];

/// 128 random bits, from which the key of every backup file is protected.
pub struct RecoveryCode(SecretBytes);

impl RecoveryCode {
    #[must_use]
    pub fn random() -> Self {
        let key = random_key();
        Self(SecretBytes::new(key.expose()[..SECRET_LENGTH].to_vec()))
    }

    /// Reads what a person typed. Nothing if it can't be a code.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| {
                let letter = match c.to_ascii_uppercase() {
                    'O' => '0',
                    'I' | 'L' => '1',
                    other => other,
                };
                LETTERS
                    .iter()
                    .position(|&known| char::from(known) == letter)
            })
            .collect::<Option<Vec<_>>>()?;
        if digits.len() != LENGTH {
            return None;
        }
        let mut bytes = vec![0_u8; SECRET_LENGTH + 2];
        for (place, digit) in digits.iter().enumerate() {
            for bit in 0..5 {
                if digit >> (4 - bit) & 1 == 1 {
                    let at = place * 5 + bit;
                    bytes[at / 8] |= 0x80 >> (at % 8);
                }
            }
        }
        let check = bytes.split_off(SECRET_LENGTH);
        let code = Self(SecretBytes::new(bytes));
        (code.check()[..] == check).then_some(code)
    }

    pub(crate) fn from_secret(secret: SecretBytes) -> Option<Self> {
        (secret.expose().len() == SECRET_LENGTH).then_some(Self(secret))
    }

    pub(crate) fn secret(&self) -> &[u8] {
        self.0.expose()
    }

    /// Seven groups of four letters and digits. It is a secret.
    #[must_use]
    pub fn text(&self) -> String {
        let bytes = SecretBytes::new([self.secret(), &self.check()[..]].concat());
        let bit = |at: usize| usize::from(bytes.expose()[at / 8] >> (7 - at % 8) & 1);
        let mut text = String::with_capacity(LENGTH + LENGTH / GROUP);
        for place in 0..LENGTH {
            if place > 0 && place % GROUP == 0 {
                text.push('-');
            }
            let digit = (0..5).fold(0, |digit, n| digit << 1 | bit(place * 5 + n));
            text.push(char::from(LETTERS[digit]));
        }
        text
    }

    /// Protects the key of each backup file.
    pub(crate) fn key(&self) -> SecretBytes {
        SecretBytes::new(self.hash("wpkeep-backup-key-v1").to_vec())
    }

    /// Tells codes apart. It says nothing about the code itself.
    pub(crate) fn id(&self) -> KeyId {
        let hash = self.hash("wpkeep-backup-key-id-v1");
        std::array::from_fn(|at| hash[at])
    }

    fn check(&self) -> [u8; 2] {
        let hash = self.hash("wpkeep-recovery-code-check-v1");
        [hash[0], hash[1] & 0xF0]
    }

    /// One hash is enough, because the secret is random and not a password.
    fn hash(&self, purpose: &str) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(purpose);
        hash.update([0]);
        hash.update(self.secret());
        hash.finalize().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_can_be_typed_in_again() {
        for _ in 0..50 {
            let code = RecoveryCode::random();
            let text = code.text();
            assert_eq!(text.len(), 34);
            let typed = text
                .to_lowercase()
                .replace('-', " ")
                .replace('0', "o")
                .replace('1', "l");
            let again = RecoveryCode::parse(&format!(" {typed}\n")).unwrap();
            assert_eq!(again.secret(), code.secret());
            assert_eq!(again.id(), code.id());
        }
        assert_ne!(RecoveryCode::random().text(), RecoveryCode::random().text());
    }

    /// Worked out with another program. Codes that people wrote down must work in every later version.
    #[test]
    fn the_code_and_its_key_never_change() {
        let code = RecoveryCode::from_secret(SecretBytes::new((0..16).collect())).unwrap();
        assert_eq!(code.text(), "000G-40R4-0M30-E209-185G-R38E-1YK8");
        assert_eq!(code.id()[..4], [221, 172, 174, 118]);
        assert_eq!(code.key().expose()[..4], [22, 41, 232, 58]);
    }

    #[test]
    fn a_typing_mistake_is_noticed() {
        let text = RecoveryCode::random().text();
        let mut missed = 0;
        for (at, old) in text.char_indices().filter(|(_, c)| *c != '-') {
            let new = if old == 'A' { "B" } else { "A" };
            let mut wrong = text.clone();
            wrong.replace_range(at..=at, new);
            missed += u32::from(RecoveryCode::parse(&wrong).is_some());
        }
        assert!(missed <= 1);
        for bad in ["", "0000", &text[1..], &format!("{text}0"), "é"] {
            assert!(RecoveryCode::parse(bad).is_none(), "{bad}");
        }
    }
}
