//! Friend codes: ten characters a player reads off one handheld and types on another, as
//! `K7Q2M-9XDA4`. A code is the first 50 bits of the SHA-256 of the handheld's public key, in
//! Crockford's base 32, whose letters leave out I, L, O and U so none is mistaken for another:
//! typed back, an O is read as 0 and an I or L as 1, and dashes, spaces and case are ignored.
//!
//! A code is a way to find a key, not a proof of one: the friend request it leads to is only
//! answered once the other player accepts it, by the name it carries.

use crate::identity::{sha256, PublicKey};

/// Crockford's base-32 digits.
const DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// How many characters a code has, the dash left out.
pub const LEN: usize = 10;

/// The code of `key`, its two halves joined by a dash.
pub fn of(key: &PublicKey) -> String {
    let digest = sha256(&key.0);
    let bits = u64::from_be_bytes(digest[..8].try_into().expect("8 bytes")) >> (64 - 5 * LEN);
    let mut code = String::with_capacity(LEN + 1);
    for i in (0..LEN).rev() {
        code.push(DIGITS[((bits >> (5 * i)) & 31) as usize] as char);
        if i == LEN / 2 {
            code.push('-');
        }
    }
    code
}

/// What a player typed, read as a code: its ten digits, without the dash, in capitals. None
/// when it is not ten of Crockford's digits.
pub fn parse(typed: &str) -> Option<String> {
    let mut code = String::with_capacity(LEN);
    for c in typed.chars() {
        let c = match c.to_ascii_uppercase() {
            '-' | ' ' | '_' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            c if DIGITS.contains(&(c as u8)) && c.is_ascii() => c,
            _ => return None,
        };
        code.push(c);
    }
    (code.len() == LEN).then_some(code)
}

/// `code` as it is shown and published: its two halves joined by a dash.
pub fn shown(code: &str) -> String {
    match parse(code) {
        Some(c) => format!("{}-{}", &c[..LEN / 2], &c[LEN / 2..]),
        None => code.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_ten_digits_and_a_dash_and_reads_back_as_itself() {
        let key = crate::identity::Identity::generate().public();
        let code = of(&key);
        assert_eq!(code.len(), LEN + 1);
        assert_eq!(&code[5..6], "-");
        assert_eq!(shown(&parse(&code).unwrap()), code);
    }

    #[test]
    fn what_is_easily_mistyped_is_read_as_meant() {
        assert_eq!(parse("ko7q2-m9xda").as_deref(), Some("K07Q2M9XDA"));
        assert_eq!(parse("K I L 2 m 9 x d a 4").as_deref(), Some("K112M9XDA4"));
        assert_eq!(parse("K7Q2M9XDA"), None, "nine digits");
        assert_eq!(parse("K7Q2M9XDAU"), None, "U is not a digit");
        assert_eq!(parse("K7Q2M9XDA!"), None);
    }

    #[test]
    fn a_known_key_has_a_known_code() {
        // the key of BIP-340's first test vector
        let key =
            PublicKey::from_hex("f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9")
                .unwrap();
        let digest = sha256(&key.0);
        let first = u64::from(digest[0]) >> 3;
        assert_eq!(of(&key).as_bytes()[0], DIGITS[first as usize]);
    }
}
