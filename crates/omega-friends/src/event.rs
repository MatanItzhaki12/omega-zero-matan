//! A Nostr event (NIP-01): what a relay keeps and passes on. Its id is the SHA-256 of the
//! serialised `[0, pubkey, created_at, kind, tags, content]`, signed with BIP-340 by its author;
//! a relay and every reader can check both.
//!
//! serde_json writes the serialisation, which matches NIP-01's for any text without control
//! characters other than the newline, tab and the like that both escape the same way. What
//! omega-zero publishes is base 64 or names stripped of control characters.

use serde_json::{json, Value};

use crate::identity::{hex, sha256, unhex, Identity, PublicKey};

/// A signed event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: [u8; 32],
    pub pubkey: PublicKey,
    pub created_at: u64,
    pub kind: u32,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub sig: [u8; 64],
}

impl Event {
    /// An event by `author`, signed.
    pub fn signed(
        author: &Identity,
        created_at: u64,
        kind: u32,
        tags: Vec<Vec<String>>,
        content: String,
    ) -> Event {
        let pubkey = author.public();
        let id = id_of(&pubkey, created_at, kind, &tags, &content);
        Event {
            sig: author.sign(&id),
            id,
            pubkey,
            created_at,
            kind,
            tags,
            content,
        }
    }

    /// The id is the event's own and its author signed it.
    pub fn verify(&self) -> bool {
        let id = id_of(
            &self.pubkey,
            self.created_at,
            self.kind,
            &self.tags,
            &self.content,
        );
        if id != self.id {
            return false;
        }
        let (Some(key), Ok(sig)) = (
            self.pubkey.verifying(),
            k256::schnorr::Signature::try_from(self.sig.as_slice()),
        ) else {
            return false;
        };
        key.verify_raw(&self.id, &sig).is_ok()
    }

    /// The first value of the first tag called `name`.
    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|t| t.first().map(String::as_str) == Some(name))
            .and_then(|t| t.get(1))
            .map(String::as_str)
    }

    pub fn id_hex(&self) -> String {
        hex(&self.id)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": hex(&self.id),
            "pubkey": self.pubkey.hex(),
            "created_at": self.created_at,
            "kind": self.kind,
            "tags": self.tags,
            "content": self.content,
            "sig": hex(&self.sig),
        })
    }

    /// An event as a relay sent it, if it has every field; whether it is genuine is
    /// [`Event::verify`]'s to say.
    pub fn from_json(value: &Value) -> Option<Event> {
        let tags = value
            .get("tags")?
            .as_array()?
            .iter()
            .map(|tag| {
                tag.as_array()?
                    .iter()
                    .map(|s| s.as_str().map(str::to_string))
                    .collect::<Option<Vec<String>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Event {
            id: unhex(value.get("id")?.as_str()?)?.try_into().ok()?,
            pubkey: PublicKey(unhex(value.get("pubkey")?.as_str()?)?.try_into().ok()?),
            created_at: value.get("created_at")?.as_u64()?,
            kind: u32::try_from(value.get("kind")?.as_u64()?).ok()?,
            tags,
            content: value.get("content")?.as_str()?.to_string(),
            sig: unhex(value.get("sig")?.as_str()?)?.try_into().ok()?,
        })
    }
}

fn id_of(
    pubkey: &PublicKey,
    created_at: u64,
    kind: u32,
    tags: &[Vec<String>],
    content: &str,
) -> [u8; 32] {
    let serialised = json!([0, pubkey.hex(), created_at, kind, tags, content]).to_string();
    sha256(serialised.as_bytes())
}

/// A tag of a name and one value.
pub fn tag(name: &str, value: &str) -> Vec<String> {
    vec![name.to_string(), value.to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_event_checks_out_and_a_changed_one_does_not() {
        let me = Identity::generate();
        let event = Event::signed(
            &me,
            1_700_000_000,
            1,
            vec![tag("t", "x")],
            "hi\n\"there\"".into(),
        );
        assert!(event.verify());
        let back = Event::from_json(&event.to_json()).unwrap();
        assert_eq!(back, event);
        assert!(back.verify());
        let mut changed = event.clone();
        changed.content.push('!');
        assert!(!changed.verify());
        let mut forged = event;
        forged.pubkey = Identity::generate().public();
        assert!(!forged.verify());
    }

    #[test]
    fn the_id_is_nip_01s_hash() {
        // a hand-checked serialisation: no spaces, the tags as arrays, the content escaped
        let key =
            PublicKey::from_hex("f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9")
                .unwrap();
        let text = format!(
            "[0,\"{}\",1,30078,[[\"d\",\"a\"]],\"line\\nnext\"]",
            key.hex()
        );
        assert_eq!(
            id_of(&key, 1, 30078, &[tag("d", "a")], "line\nnext"),
            sha256(text.as_bytes())
        );
    }

    #[test]
    fn bip_340s_vectors_sign_and_verify() {
        // bitcoin/bips bip-0340/test-vectors.csv, vectors 0 and 1, signed with their aux_rand
        let cases = [
            (
                "0000000000000000000000000000000000000000000000000000000000000003",
                "0000000000000000000000000000000000000000000000000000000000000000",
                "0000000000000000000000000000000000000000000000000000000000000000",
                "e907831f80848d1069a5371b402410364bdf1c5f8307b0084c55f1ce2dca821525f66a4a85ea8b71e482a74f382d2ce5ebeee8fdb2172f477df4900d310536c0",
            ),
            (
                "b7e151628aed2a6abf7158809cf4f3c762e7160f38b4da56a784d9045190cfef",
                "0000000000000000000000000000000000000000000000000000000000000001",
                "243f6a8885a308d313198a2e03707344a4093822299f31d0082efa98ec4e6c89",
                "6896bd60eeae296db48a229ff71dfe071bde413e6d43f917dc8dcf8c78de33418906d11ac976abccb20b091292bff4ea897efcb639ea871cfa95f6de339e4b0a",
            ),
        ];
        for (secret, aux, msg, sig) in cases {
            let key = k256::schnorr::SigningKey::from_slice(&unhex(secret).unwrap()).unwrap();
            let aux: [u8; 32] = unhex(aux).unwrap().try_into().unwrap();
            let signed = key.sign_raw(&unhex(msg).unwrap(), &aux).unwrap();
            assert_eq!(hex(&signed.to_bytes()), sig);
        }
    }
}
