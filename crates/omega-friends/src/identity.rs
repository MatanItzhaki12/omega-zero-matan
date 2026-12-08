//! Who this handheld is to its friends: a secp256k1 key, made the first time friends are switched
//! on and kept on the card. Its public half is the handheld's address on the relays; the secret
//! half signs what it sends and opens what is sent to it, and never leaves the card.

use std::fmt;
use std::io;
use std::path::Path;

use k256::schnorr::{SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

/// A handheld's public key: the x coordinate of its point, as BIP-340 and Nostr give it.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    /// The key written as 64 lowercase hex digits, as Nostr writes it.
    pub fn hex(&self) -> String {
        hex(&self.0)
    }

    /// A key read from 64 hex digits, if they are a point on the curve.
    pub fn from_hex(text: &str) -> Option<PublicKey> {
        let bytes: [u8; 32] = unhex(text)?.try_into().ok()?;
        VerifyingKey::from_slice(&bytes).ok()?;
        Some(PublicKey(bytes))
    }

    pub(crate) fn verifying(&self) -> Option<VerifyingKey> {
        VerifyingKey::from_slice(&self.0).ok()
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", &self.hex()[..12])
    }
}

/// The handheld's own key pair.
#[derive(Clone)]
pub struct Identity {
    key: SigningKey,
}

impl Identity {
    /// A new key pair, from the system's random numbers.
    pub fn generate() -> Identity {
        loop {
            let secret: [u8; 32] = random();
            if let Ok(key) = SigningKey::from_slice(&secret) {
                return Identity { key };
            }
        }
    }

    /// The key pair whose secret is `secret`, 64 hex digits.
    pub fn from_hex(secret: &str) -> Option<Identity> {
        let bytes = unhex(secret.trim())?;
        Some(Identity {
            key: SigningKey::from_slice(&bytes).ok()?,
        })
    }

    /// The key kept at `path`, or a new one made and kept there, readable by its owner alone.
    pub fn load_or_create(path: &Path) -> io::Result<Identity> {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Some(identity) = Identity::from_hex(&text) {
                return Ok(identity);
            }
        }
        let identity = Identity::generate();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::book::write_private(path, &hex(&identity.key.to_bytes()))?;
        Ok(identity)
    }

    pub fn public(&self) -> PublicKey {
        PublicKey(self.key.verifying_key().to_bytes().into())
    }

    /// The friend code others type to find this handheld.
    pub fn code(&self) -> String {
        crate::code::of(&self.public())
    }

    /// A BIP-340 signature of the 32-byte `digest`.
    pub fn sign(&self, digest: &[u8; 32]) -> [u8; 64] {
        let aux: [u8; 32] = random();
        let signature = self
            .key
            .sign_raw(digest, &aux)
            .expect("a 32-byte digest is always signed");
        signature.to_bytes()
    }

    /// The NIP-44 conversation key between this handheld and `other`: the same from both ends.
    pub fn conversation_key(&self, other: &PublicKey) -> Option<[u8; 32]> {
        let point = other.verifying()?;
        let shared = k256::ecdh::diffie_hellman(self.key.as_nonzero_scalar(), point.as_affine());
        let x: [u8; 32] = shared.raw_secret_bytes().as_slice().try_into().ok()?;
        Some(crate::nip44::conversation_key(&x))
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({:?})", self.public())
    }
}

/// `N` bytes from the system's random numbers.
pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    bytes
}

/// SHA-256 of `bytes`.
pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    out
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    text.as_bytes()
        .chunks(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_kept_on_the_card_is_the_one_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Config/friends/key");
        let made = Identity::load_or_create(&path).unwrap();
        let read = Identity::load_or_create(&path).unwrap();
        assert_eq!(made.public(), read.public());
        assert_eq!(made.code(), read.code());
    }

    #[test]
    fn both_ends_reach_the_same_conversation_key() {
        let (a, b) = (Identity::generate(), Identity::generate());
        assert_eq!(
            a.conversation_key(&b.public()),
            b.conversation_key(&a.public())
        );
    }

    #[test]
    fn hex_goes_both_ways_and_refuses_what_is_not_hex() {
        assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
        assert_eq!(unhex("00AB10"), Some(vec![0, 0xab, 0x10]));
        assert_eq!(unhex("0g"), None);
        assert_eq!(unhex("abc"), None);
        assert_eq!(PublicKey::from_hex("zz"), None);
    }
}
