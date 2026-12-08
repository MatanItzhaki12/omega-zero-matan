//! The friends list as it is kept on the card, in `Config/friends/friends.json`: each friend's
//! key, name and the key their presence is sealed with; the requests sent and not yet answered;
//! those received and not yet accepted; this handheld's own presence key; and how far its letters
//! have been read.

use std::io;
use std::path::Path;

use serde_json::{json, Value};

use crate::identity::{hex, random, unhex, PublicKey};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Friend {
    pub key: PublicKey,
    pub name: String,
    /// The key the friend's presence is sealed with, once they have handed it over.
    pub presence_key: Option<[u8; 32]>,
}

/// A friend request sent, waiting for its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub key: PublicKey,
    pub name: String,
}

/// A friend request received, waiting to be accepted or declined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub key: PublicKey,
    pub name: String,
    pub presence_key: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    pub friends: Vec<Friend>,
    pub asked: Vec<Asked>,
    pub requests: Vec<Request>,
    /// The key this handheld's presence is sealed with, held by every friend.
    pub presence_key: [u8; 32],
    /// The newest letter read, in seconds since 1970: letters are asked for from there on.
    pub since: u64,
}

impl Book {
    /// An empty list, reading letters from `now` on.
    pub fn new(now: u64) -> Book {
        Book {
            friends: Vec::new(),
            asked: Vec::new(),
            requests: Vec::new(),
            presence_key: random(),
            since: now,
        }
    }

    /// The list kept at `path`, or an empty one when there is none or it cannot be read.
    pub fn load(path: &Path, now: u64) -> Book {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| Book::parse(&text))
            .unwrap_or_else(|| Book::new(now))
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_private(path, &self.to_json())
    }

    pub fn friend(&self, key: &PublicKey) -> Option<&Friend> {
        self.friends.iter().find(|f| f.key == *key)
    }

    pub fn friend_mut(&mut self, key: &PublicKey) -> Option<&mut Friend> {
        self.friends.iter_mut().find(|f| f.key == *key)
    }

    /// `key` made a friend, named `name`, its presence sealed with `presence_key`; any request
    /// to or from it is done with.
    pub fn befriend(&mut self, key: PublicKey, name: String, presence_key: [u8; 32]) {
        self.asked.retain(|a| a.key != key);
        self.requests.retain(|r| r.key != key);
        match self.friend_mut(&key) {
            Some(friend) => {
                friend.name = name;
                friend.presence_key = Some(presence_key);
            }
            None => self.friends.push(Friend {
                key,
                name,
                presence_key: Some(presence_key),
            }),
        }
    }

    /// Everything about `key` forgotten: a friend, or a request either way.
    pub fn forget(&mut self, key: &PublicKey) -> bool {
        let before = self.friends.len() + self.asked.len() + self.requests.len();
        self.friends.retain(|f| f.key != *key);
        self.asked.retain(|a| a.key != *key);
        self.requests.retain(|r| r.key != *key);
        before != self.friends.len() + self.asked.len() + self.requests.len()
    }

    fn to_json(&self) -> String {
        let friends: Vec<Value> = self
            .friends
            .iter()
            .map(|f| {
                json!({
                    "key": f.key.hex(),
                    "name": f.name,
                    "presence_key": f.presence_key.map(|k| hex(&k)),
                })
            })
            .collect();
        let asked: Vec<Value> = self
            .asked
            .iter()
            .map(|a| json!({ "key": a.key.hex(), "name": a.name }))
            .collect();
        let requests: Vec<Value> = self
            .requests
            .iter()
            .map(|r| {
                json!({
                    "key": r.key.hex(),
                    "name": r.name,
                    "presence_key": hex(&r.presence_key),
                })
            })
            .collect();
        let book = json!({
            "friends": friends,
            "asked": asked,
            "requests": requests,
            "presence_key": hex(&self.presence_key),
            "since": self.since,
        });
        serde_json::to_string_pretty(&book).expect("a list always serialises") + "\n"
    }

    fn parse(text: &str) -> Option<Book> {
        let value: Value = serde_json::from_str(text).ok()?;
        let key32 =
            |v: Option<&Value>| -> Option<[u8; 32]> { unhex(v?.as_str()?)?.try_into().ok() };
        let key = |v: &Value| PublicKey::from_hex(v.get("key")?.as_str()?);
        let name = |v: &Value| Some(v.get("name")?.as_str()?.to_string());
        let list = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Some(Book {
            friends: list("friends")
                .iter()
                .filter_map(|f| {
                    Some(Friend {
                        key: key(f)?,
                        name: name(f)?,
                        presence_key: key32(f.get("presence_key")),
                    })
                })
                .collect(),
            asked: list("asked")
                .iter()
                .filter_map(|a| {
                    Some(Asked {
                        key: key(a)?,
                        name: name(a)?,
                    })
                })
                .collect(),
            requests: list("requests")
                .iter()
                .filter_map(|r| {
                    Some(Request {
                        key: key(r)?,
                        name: name(r)?,
                        presence_key: key32(r.get("presence_key"))?,
                    })
                })
                .collect(),
            presence_key: key32(value.get("presence_key"))?,
            since: value.get("since")?.as_u64()?,
        })
    }
}

/// `text` written to `path` whole, through a file beside it, readable by its owner alone: the
/// key and the list hold what only this handheld should know.
pub(crate) fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".new");
    let temp = std::path::PathBuf::from(temp);
    {
        use std::io::Write as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    #[test]
    fn a_list_kept_on_the_card_reads_back_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("friends.json");
        let mut book = Book::new(1_700_000_000);
        let (a, b, c) = (
            Identity::generate().public(),
            Identity::generate().public(),
            Identity::generate().public(),
        );
        book.befriend(a, "Dana".into(), [3; 32]);
        book.asked.push(Asked {
            key: b,
            name: "Sam".into(),
        });
        book.requests.push(Request {
            key: c,
            name: "Kim".into(),
            presence_key: [4; 32],
        });
        book.save(&path).unwrap();
        assert_eq!(Book::load(&path, 0), book);
    }

    #[test]
    fn befriending_settles_a_request_and_forgetting_clears_it() {
        let mut book = Book::new(0);
        let key = Identity::generate().public();
        book.asked.push(Asked {
            key,
            name: "Sam".into(),
        });
        book.befriend(key, "Sam".into(), [1; 32]);
        assert!(book.asked.is_empty());
        assert_eq!(book.friends.len(), 1);
        assert!(book.forget(&key));
        assert!(!book.forget(&key));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("friends.json");
        std::fs::write(&path, "{not json").unwrap();
        let book = Book::load(&path, 5);
        assert!(book.friends.is_empty());
        assert_eq!(book.since, 5);
    }
}
