//! NIP-44 version 2: how two Nostr keys write to each other so that only they can read it. The
//! conversation key is HKDF-extract of their shared point's x coordinate; each message has a
//! random 32-byte nonce, from which HKDF-expand makes a ChaCha20 key and nonce and an HMAC key.
//! The text is padded to hide its length, encrypted, and sent as base 64 with its version byte,
//! nonce and MAC.
//!
//! Friends' presence uses the same sealing with a key of its own, the presence key, rather than a
//! conversation key: one sealed message every friend holding that key can open.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use chacha20::cipher::{KeyIvInit, StreamCipher};
use chacha20::ChaCha20;
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

const VERSION: u8 = 2;
const SALT: &[u8] = b"nip44-v2";

/// Why a message could not be sealed or opened.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Empty, or longer than 65535 bytes.
    Length,
    /// Not version 2, or not base 64, or the wrong size.
    Format,
    /// The MAC does not match: not sealed with this key, or changed on the way.
    Mac,
    /// The padding or the text inside is not what was sealed.
    Padding,
}

/// The conversation key from two keys' shared x coordinate.
pub fn conversation_key(shared_x: &[u8; 32]) -> [u8; 32] {
    let (prk, _) = Hkdf::<Sha256>::extract(Some(SALT), shared_x);
    prk.into()
}

/// `text` sealed with `key`, under a random nonce.
pub fn encrypt(key: &[u8; 32], text: &str) -> Result<String, Error> {
    encrypt_with_nonce(key, &crate::identity::random(), text)
}

/// `text` sealed with `key` under `nonce`: only the tests choose a nonce.
pub fn encrypt_with_nonce(key: &[u8; 32], nonce: &[u8; 32], text: &str) -> Result<String, Error> {
    let (chacha_key, chacha_nonce, hmac_key) = message_keys(key, nonce);
    let mut body = pad(text.as_bytes())?;
    ChaCha20::new(&chacha_key.into(), &chacha_nonce.into()).apply_keystream(&mut body);
    let mac = mac(&hmac_key, nonce, &body);
    let mut payload = Vec::with_capacity(1 + 32 + body.len() + 32);
    payload.push(VERSION);
    payload.extend_from_slice(nonce);
    payload.extend_from_slice(&body);
    payload.extend_from_slice(&mac);
    Ok(STANDARD.encode(payload))
}

/// The text `payload` holds, sealed with `key`.
pub fn decrypt(key: &[u8; 32], payload: &str) -> Result<String, Error> {
    if !(132..=87_472).contains(&payload.len()) || payload.starts_with('#') {
        return Err(Error::Format);
    }
    let data = STANDARD.decode(payload).map_err(|_| Error::Format)?;
    if !(99..=65_603).contains(&data.len()) || data[0] != VERSION {
        return Err(Error::Format);
    }
    let nonce: [u8; 32] = data[1..33].try_into().expect("32 bytes");
    let (body, tag) = data[33..].split_at(data.len() - 33 - 32);
    let (chacha_key, chacha_nonce, hmac_key) = message_keys(key, &nonce);
    let mut check = Hmac::<Sha256>::new_from_slice(&hmac_key).expect("any key length");
    check.update(&nonce);
    check.update(body);
    check.verify_slice(tag).map_err(|_| Error::Mac)?;
    let mut body = body.to_vec();
    ChaCha20::new(&chacha_key.into(), &chacha_nonce.into()).apply_keystream(&mut body);
    unpad(&body)
}

/// The ChaCha20 key and nonce and the HMAC key for one message.
fn message_keys(key: &[u8; 32], nonce: &[u8; 32]) -> ([u8; 32], [u8; 12], [u8; 32]) {
    let hkdf = Hkdf::<Sha256>::from_prk(key).expect("a 32-byte key");
    let mut out = [0; 76];
    hkdf.expand(nonce, &mut out).expect("76 bytes is in range");
    (
        out[..32].try_into().expect("32 bytes"),
        out[32..44].try_into().expect("12 bytes"),
        out[44..].try_into().expect("32 bytes"),
    )
}

fn mac(key: &[u8; 32], nonce: &[u8; 32], body: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any key length");
    mac.update(nonce);
    mac.update(body);
    mac.finalize().into_bytes().into()
}

/// How long a text of `len` bytes is once padded: 32 bytes at least, and past that a step of an
/// eighth of the next power of two, never less than 32.
pub fn padded_len(len: usize) -> usize {
    if len <= 32 {
        return 32;
    }
    let next_power = 1 << (usize::BITS - (len - 1).leading_zeros());
    let chunk = if next_power <= 256 {
        32
    } else {
        next_power / 8
    };
    chunk * ((len - 1) / chunk + 1)
}

fn pad(text: &[u8]) -> Result<Vec<u8>, Error> {
    let len = u16::try_from(text.len()).map_err(|_| Error::Length)?;
    if len == 0 {
        return Err(Error::Length);
    }
    let mut out = Vec::with_capacity(2 + padded_len(text.len()));
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(text);
    out.resize(2 + padded_len(text.len()), 0);
    Ok(out)
}

fn unpad(padded: &[u8]) -> Result<String, Error> {
    let len = usize::from(u16::from_be_bytes([padded[0], padded[1]]));
    if len == 0 || padded.len() != 2 + padded_len(len) {
        return Err(Error::Padding);
    }
    String::from_utf8(padded[2..2 + len].to_vec()).map_err(|_| Error::Padding)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{unhex, Identity, PublicKey};

    fn bytes32(text: &str) -> [u8; 32] {
        unhex(text).unwrap().try_into().unwrap()
    }

    // from paulmillr/nip44's nip44.vectors.json, v2's valid get_conversation_key and
    // encrypt_decrypt, and its invalid decrypt
    #[test]
    fn the_conversation_key_is_the_published_one() {
        let me =
            Identity::from_hex("315e59ff51cb9209768cf7da80791ddcaae56ac9775eb25b6dee1234bc5d2268")
                .unwrap();
        let other =
            PublicKey::from_hex("c2f9d9948dc8c7c38321e4b85c8558872eafa0641cd269db76848a6073e69133")
                .unwrap();
        assert_eq!(
            me.conversation_key(&other).unwrap(),
            bytes32("3dfef0ce2a4d80a25e7a328accf73448ef67096f65f79588e358d9a0eb9013f1")
        );
    }

    #[test]
    fn messages_seal_to_the_published_payloads_and_open_again() {
        let one = Identity::from_hex(&format!("{:064x}", 1)).unwrap();
        let two = Identity::from_hex(&format!("{:064x}", 2)).unwrap();
        let key = one.conversation_key(&two.public()).unwrap();
        assert_eq!(
            key,
            bytes32("c41c775356fd92eadc63ff5a0dc1da211b268cbea22316767095b2871ea1412d")
        );
        let cases = [
            (
                "0000000000000000000000000000000000000000000000000000000000000001",
                "a",
                "AgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABee0G5VSK0/9YypIObAtDKfYEAjD35uVkHyB0F4DwrcNaCXlCWZKaArsGrY6M9wnuTMxWfp1RTN9Xga8no+kF5Vsb",
            ),
            (
                "f00000000000000000000000000000f00000000000000000000000000000000f",
                "\u{1f355}\u{1fac3}",
                "AvAAAAAAAAAAAAAAAAAAAPAAAAAAAAAAAAAAAAAAAAAPSKSK6is9ngkX2+cSq85Th16oRTISAOfhStnixqZziKMDvB0QQzgFZdjLTPicCJaV8nDITO+QfaQ61+KbWQIOO2Yj",
            ),
        ];
        for (nonce, text, payload) in cases {
            assert_eq!(
                encrypt_with_nonce(&key, &bytes32(nonce), text).unwrap(),
                payload
            );
            assert_eq!(decrypt(&key, payload).unwrap(), text);
        }
    }

    #[test]
    fn padding_follows_the_published_lengths() {
        for (len, padded) in [
            (16, 32),
            (32, 32),
            (33, 64),
            (37, 64),
            (45, 64),
            (49, 64),
            (64, 64),
            (65, 96),
            (100, 128),
            (111, 128),
            (200, 224),
            (250, 256),
            (320, 320),
            (383, 384),
        ] {
            assert_eq!(padded_len(len), padded, "{len}");
        }
    }

    #[test]
    fn what_was_not_sealed_with_the_key_is_refused() {
        let key = bytes32("ca2527a037347b91bea0c8a30fc8d9600ffd81ec00038671e3a0f0cb0fc9f642");
        let unknown = "#Atqupco0WyaOW2IGDKcshwxI9xO8HgD/P8Ddt46CbxDbrhdG8VmJdU0MIDf06CUvEvdnr1cp1fiMtlM/GrE92xAc1K5odTpCzUB+mjXgbaqtntBUbTToSUoT0ovrlPwzGjyp";
        assert_eq!(decrypt(&key, unknown), Err(Error::Format));
        let sealed = encrypt(&key, "hello").unwrap();
        let other = bytes32("36f04e558af246352dcf73b692fbd3646a2207bd8abd4b1cd26b234db84d9481");
        assert_eq!(decrypt(&other, &sealed), Err(Error::Mac));
        assert_eq!(encrypt(&key, ""), Err(Error::Length));
    }
}
