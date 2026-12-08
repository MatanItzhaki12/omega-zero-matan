//! Friends at work: one thread that keeps a link open to two relays, publishes this handheld's
//! profile (its name, under its friend code) and its presence, follows its friends' presence,
//! and reads and sends letters. The app talks to it with [`Command`]s and hears back
//! [`News`], as it does Wi-Fi's worker; nothing here ever waits on the screen's thread.
//!
//! On the relays, all of it is kind 30078 (NIP-78, an app's own data) and one kind of letter:
//!
//! - profile: kind 30078, `d` = `omega-zero/profile`, `c` = the friend code; the name, in the
//!   clear, for a code typed on another handheld to find.
//! - presence: kind 30078, `d` = `omega-zero/presence`; sealed with the presence key, which
//!   every friend holds and no one else. Sent when it changes and every two minutes.
//! - letter: kind [`KIND_LETTER`], `p` = the handheld it is for; sealed with NIP-44 between the
//!   two keys.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{json, Value};

use crate::book::Book;
use crate::event::{tag, Event};
use crate::identity::{Identity, PublicKey};
use crate::message::{clean_name, Game, Invite, Letter, Presence, Room};
use crate::nip44;
use crate::relay::{Connect, Link};

/// The relays tried, in order: two are kept open, the next taking over from one that fails.
pub const RELAYS: [&str; 4] = [
    "wss://relay.damus.io",
    "wss://nos.lol",
    "wss://relay.primal.net",
    "wss://relay.nostr.band",
];

/// NIP-78's kind for an app's own data, addressable by its `d` tag.
pub const KIND_APP: u32 = 30_078;
/// omega-zero's letters from one handheld to another.
pub const KIND_LETTER: u32 = 4_447;
const PROFILE: &str = "omega-zero/profile";
const PRESENCE: &str = "omega-zero/presence";

/// How often presence is sent again while it has not changed.
pub const HEARTBEAT_SECS: u64 = 120;
/// How long after its last presence a friend still counts as online: two heartbeats missed
/// and a little more.
pub const ONLINE_SECS: u64 = 2 * HEARTBEAT_SECS + 90;
/// The least time between two presences sent for a change, so a game going in and out does not
/// send one each time.
const PRESENCE_GAP_SECS: u64 = 3;
/// How long a friend code is looked for before it is said not to be found.
pub const FIND_SECS: u64 = 10;
/// An invite older than this is passed over: the room it is for has likely closed.
pub const INVITE_SECS: u64 = 10 * 60;
/// How many relays are kept open at once.
const OPEN_RELAYS: usize = 2;
/// How long a relay that failed is left before it is tried again, doubling up to the last.
const RETRY_SECS: [u64; 5] = [5, 15, 30, 60, 300];

/// What this handheld shows its friends, as Settings › Friends has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub name: String,
    /// Friends see this handheld online. Off, it shows offline to them.
    pub show_online: bool,
    /// Friends see the game being played.
    pub show_game: bool,
}

/// What is being played now, and the room hosted for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Playing {
    pub game: Option<Game>,
    pub room: Option<Room>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Settings(Settings),
    Playing(Playing),
    /// Wi-Fi has a network joined, or has lost it.
    Network(bool),
    /// The handheld is going to sleep or powering off (true), or is back (false).
    Away(bool),
    /// Find the handheld with this code and ask it to be friends.
    Add(String),
    Accept(PublicKey),
    Decline(PublicKey),
    Remove(PublicKey),
    Invite(PublicKey, Invite),
    Stop,
}

/// A friend's presence as last heard, and when it was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub at: u64,
    pub presence: Presence,
}

/// A friend as the list shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Friend {
    pub key: PublicKey,
    pub name: String,
    pub seen: Option<Seen>,
}

impl Friend {
    /// Online at `now`: they said so, and not too long ago.
    pub fn online(&self, now: u64) -> bool {
        self.seen
            .as_ref()
            .is_some_and(|s| s.presence.online && now.saturating_sub(s.at) <= ONLINE_SECS)
    }

    /// The game they play, while they are online.
    pub fn game(&self, now: u64) -> Option<&Game> {
        self.online(now)
            .then(|| self.seen.as_ref()?.presence.game.as_ref())
            .flatten()
    }

    /// The room they host, while they are online.
    pub fn room(&self, now: u64) -> Option<&Room> {
        self.online(now)
            .then(|| self.seen.as_ref()?.presence.room.as_ref())
            .flatten()
    }
}

/// Someone known to the list who is not a friend yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub key: PublicKey,
    pub name: String,
}

/// The whole list, as it stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub friends: Vec<Friend>,
    /// Requests received, to accept or decline.
    pub requests: Vec<Pending>,
    /// Requests sent, not yet answered.
    pub asked: Vec<Pending>,
    /// A relay is open.
    pub connected: bool,
}

/// Why a code typed did not lead to a request.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AddFail {
    /// Not ten of a friend code's characters.
    BadCode,
    /// No handheld with that code was found.
    NotFound,
    /// The code is this handheld's own.
    Yourself,
    /// Already friends.
    Already,
    /// No relay could be reached.
    Offline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    Snapshot(Snapshot),
    /// A code typed was found and asked, by the name it goes by; or why not.
    Added(Result<String, AddFail>),
    /// Someone asked to be friends.
    Request {
        name: String,
    },
    /// A request sent was accepted.
    Accepted {
        name: String,
    },
    Invite {
        from: PublicKey,
        name: String,
        invite: Invite,
    },
}

/// The friends thread, as the app holds it.
pub struct Friends {
    commands: Sender<Command>,
    news: Receiver<News>,
    code: String,
    thread: Option<JoinHandle<()>>,
}

impl Friends {
    /// Friends started for the card's `Config/friends` folder `dir`, reaching relays through
    /// `connect`.
    pub fn start(
        dir: &Path,
        settings: Settings,
        relays: Vec<String>,
        connect: Box<dyn Connect>,
    ) -> std::io::Result<Friends> {
        let (commands, inbox) = channel();
        let (outbox, news) = channel();
        let mut worker = Worker::open(dir, settings, relays, connect, inbox, outbox, now_secs())?;
        let code = worker.me.code();
        let thread = std::thread::Builder::new()
            .name("omega-friends".into())
            .spawn(move || {
                while worker.step(now_secs()) {
                    if worker.idle() {
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            })?;
        Ok(Friends {
            commands,
            news,
            code,
            thread: Some(thread),
        })
    }

    /// This handheld's friend code.
    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn send(&self, command: Command) {
        // a worker gone has nothing left to tell
        let _ = self.commands.send(command);
    }

    /// What the worker has said since last asked.
    pub fn news(&self) -> Vec<News> {
        self.news.try_iter().collect()
    }
}

impl Drop for Friends {
    /// The worker is told to stop and left to: it says goodbye to its friends on the way out,
    /// and the screen's thread never waits on a relay for it.
    fn drop(&mut self) {
        self.send(Command::Stop);
        drop(self.thread.take());
    }
}

/// Seconds since 1970, as events are stamped.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

struct Slot {
    url: String,
    link: Option<Box<dyn Link>>,
    retry_at: u64,
    failures: usize,
}

struct Lookup {
    code: String,
    since: u64,
    /// The relays that said they had nothing more.
    done: usize,
}

/// The friends thread's state, stepped one turn at a time: by its thread, or by a test.
pub struct Worker {
    me: Identity,
    file: PathBuf,
    book: Book,
    settings: Settings,
    playing: Playing,
    connect: Box<dyn Connect>,
    slots: Vec<Slot>,
    network: bool,
    away: bool,
    commands: Receiver<Command>,
    news: Sender<News>,
    seen: HashMap<PublicKey, Seen>,
    read: HashSet<[u8; 32]>,
    lookups: Vec<Lookup>,
    /// When presence was last sent, and whether it needs sending again.
    sent_at: u64,
    presence_due: bool,
    last_snapshot: Option<Snapshot>,
    busy: bool,
    /// The time of the step under way.
    now: u64,
}

impl Worker {
    /// The worker for the folder `dir`, its key and list read from it or made there.
    pub fn open(
        dir: &Path,
        settings: Settings,
        relays: Vec<String>,
        connect: Box<dyn Connect>,
        commands: Receiver<Command>,
        news: Sender<News>,
        now: u64,
    ) -> std::io::Result<Worker> {
        let me = Identity::load_or_create(&dir.join("key"))?;
        let file = dir.join("friends.json");
        let book = Book::load(&file, now);
        Ok(Worker {
            me,
            file,
            book,
            settings,
            playing: Playing::default(),
            connect,
            slots: relays
                .into_iter()
                .map(|url| Slot {
                    url,
                    link: None,
                    retry_at: 0,
                    failures: 0,
                })
                .collect(),
            network: false,
            away: false,
            commands,
            news,
            seen: HashMap::new(),
            read: HashSet::new(),
            lookups: Vec::new(),
            sent_at: 0,
            presence_due: true,
            last_snapshot: None,
            busy: false,
            now,
        })
    }

    pub fn code(&self) -> String {
        self.me.code()
    }

    /// Nothing came in on the last step: the thread may rest a moment.
    pub fn idle(&self) -> bool {
        !self.busy
    }

    /// One turn: commands, relays opened or reopened, what they sent, what is due. False once
    /// stopped.
    pub fn step(&mut self, now: u64) -> bool {
        self.busy = false;
        self.now = now;
        loop {
            match self.commands.try_recv() {
                Ok(Command::Stop) | Err(TryRecvError::Disconnected) => {
                    self.away = true;
                    self.publish_presence(now);
                    return false;
                }
                Ok(command) => {
                    self.busy = true;
                    self.command(command, now);
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if self.network {
            self.open_relays(now);
            self.read_relays(now);
            self.lookups_due(now);
            let heartbeat = !self.away
                && self.settings.show_online
                && now.saturating_sub(self.sent_at) >= HEARTBEAT_SECS;
            if (self.presence_due && now.saturating_sub(self.sent_at) >= PRESENCE_GAP_SECS)
                || heartbeat
            {
                self.publish_presence(now);
            }
        }
        self.report();
        true
    }

    fn command(&mut self, command: Command, now: u64) {
        match command {
            Command::Settings(settings) => {
                let renamed = settings.name != self.settings.name;
                self.settings = settings;
                if renamed {
                    self.publish_profile(now);
                }
                self.presence_due = true;
            }
            Command::Playing(playing) => {
                if playing != self.playing {
                    self.playing = playing;
                    self.presence_due = true;
                }
            }
            Command::Network(on) => {
                self.network = on;
                if !on {
                    for slot in &mut self.slots {
                        slot.link = None;
                        slot.retry_at = 0;
                    }
                }
            }
            Command::Away(away) => {
                self.away = away;
                if away {
                    self.publish_presence(now);
                } else {
                    self.presence_due = true;
                }
            }
            Command::Add(typed) => self.add(&typed, now),
            Command::Accept(key) => self.accept(key, now),
            Command::Decline(key) => {
                self.book.requests.retain(|r| r.key != key);
                self.save();
            }
            Command::Remove(key) => self.remove(key, now),
            Command::Invite(key, invite) => {
                if self.book.friend(&key).is_some() {
                    self.send_letter(&key, &Letter::Invite(invite), now);
                }
            }
            Command::Stop => {}
        }
    }

    fn add(&mut self, typed: &str, now: u64) {
        let Some(code) = crate::code::parse(typed) else {
            return self.tell(News::Added(Err(AddFail::BadCode)));
        };
        if crate::code::parse(&self.me.code()).as_deref() == Some(code.as_str()) {
            return self.tell(News::Added(Err(AddFail::Yourself)));
        }
        if !self.connected() {
            return self.tell(News::Added(Err(AddFail::Offline)));
        }
        let find = json!(["REQ", find_id(&code), {
            "kinds": [KIND_APP], "#d": [PROFILE], "#c": [code], "limit": 4,
        }]);
        self.broadcast(&find);
        self.lookups.retain(|l| l.code != code);
        self.lookups.push(Lookup {
            code,
            since: now,
            done: 0,
        });
    }

    fn accept(&mut self, key: PublicKey, now: u64) {
        let Some(request) = self.book.requests.iter().find(|r| r.key == key).cloned() else {
            return;
        };
        self.book
            .befriend(key, request.name.clone(), request.presence_key);
        let letter = Letter::Accept {
            name: self.settings.name.clone(),
            key: self.book.presence_key,
        };
        self.send_letter(&key, &letter, now);
        self.friends_changed(now);
    }

    fn remove(&mut self, key: PublicKey, now: u64) {
        let was_friend = self.book.friend(&key).is_some();
        if !self.book.forget(&key) {
            return;
        }
        self.seen.remove(&key);
        if was_friend {
            self.send_letter(&key, &Letter::Remove, now);
            self.new_presence_key(now);
        }
        self.friends_changed(now);
    }

    /// A presence key made anew and handed to every friend left, so one removed can no longer
    /// read where this handheld is.
    fn new_presence_key(&mut self, now: u64) {
        self.book.presence_key = crate::identity::random();
        let letter = Letter::Key {
            key: self.book.presence_key,
        };
        let keys: Vec<PublicKey> = self.book.friends.iter().map(|f| f.key).collect();
        for key in keys {
            self.send_letter(&key, &letter, now);
        }
    }

    /// The list changed: kept, the friends' presence followed anew, and this handheld's sent.
    fn friends_changed(&mut self, now: u64) {
        self.save();
        let follow = self.follow_friends();
        self.broadcast(&follow);
        self.presence_due = true;
        self.sent_at = self.sent_at.min(now.saturating_sub(PRESENCE_GAP_SECS));
    }

    fn connected(&self) -> bool {
        self.slots.iter().any(|s| s.link.is_some())
    }

    fn open_relays(&mut self, now: u64) {
        let open = self.slots.iter().filter(|s| s.link.is_some()).count();
        if open >= OPEN_RELAYS {
            return;
        }
        let Some(at) = self
            .slots
            .iter()
            .position(|s| s.link.is_none() && now >= s.retry_at)
        else {
            return;
        };
        self.busy = true;
        match self.connect.connect(&self.slots[at].url) {
            Ok(link) => {
                let slot = &mut self.slots[at];
                slot.link = Some(link);
                slot.failures = 0;
                self.greet(at, now);
            }
            Err(_) => self.fail(at, now),
        }
    }

    fn fail(&mut self, at: usize, now: u64) {
        let slot = &mut self.slots[at];
        slot.link = None;
        slot.retry_at = now + RETRY_SECS[slot.failures.min(RETRY_SECS.len() - 1)];
        slot.failures += 1;
    }

    /// What a relay just opened is told: the profile and presence, and what to send on.
    fn greet(&mut self, at: usize, now: u64) {
        let mut out = vec![
            json!(["EVENT", self.profile_event(now).to_json()]),
            json!(["REQ", "inbox", {
                "kinds": [KIND_LETTER], "#p": [self.me.public().hex()], "since": self.book.since,
            }]),
            self.follow_friends(),
            json!(["EVENT", self.presence_event(now).to_json()]),
        ];
        out.extend(self.lookups.iter().map(|l| {
            json!(["REQ", find_id(&l.code), {
                "kinds": [KIND_APP], "#d": [PROFILE], "#c": [l.code], "limit": 4,
            }])
        }));
        for message in out {
            if !self.send_to(at, &message, now) {
                return;
            }
        }
    }

    fn follow_friends(&self) -> Value {
        if self.book.friends.is_empty() {
            return json!(["CLOSE", "friends"]);
        }
        let authors: Vec<String> = self.book.friends.iter().map(|f| f.key.hex()).collect();
        json!(["REQ", "friends", { "kinds": [KIND_APP], "#d": [PRESENCE], "authors": authors }])
    }

    fn send_to(&mut self, at: usize, message: &Value, now: u64) -> bool {
        let Some(link) = &mut self.slots[at].link else {
            return false;
        };
        if link.send(message).is_err() {
            self.fail(at, now);
            return false;
        }
        true
    }

    fn broadcast(&mut self, message: &Value) {
        let now = self.now;
        for at in 0..self.slots.len() {
            self.send_to(at, message, now);
        }
    }

    fn read_relays(&mut self, now: u64) {
        for at in 0..self.slots.len() {
            // a few at a time, so one busy relay does not keep the others waiting
            for _ in 0..32 {
                let Some(link) = &mut self.slots[at].link else {
                    break;
                };
                match link.poll() {
                    Ok(Some(message)) => {
                        self.busy = true;
                        self.received(&message, now);
                    }
                    Ok(None) => break,
                    Err(_) => {
                        self.fail(at, now);
                        break;
                    }
                }
            }
        }
    }

    fn received(&mut self, message: &Value, now: u64) {
        let Some(parts) = message.as_array() else {
            return;
        };
        match parts.first().and_then(Value::as_str) {
            Some("EVENT") => {
                let sub = parts.get(1).and_then(Value::as_str).unwrap_or("");
                if let Some(event) = parts.get(2).and_then(Event::from_json) {
                    self.event(sub, event, now);
                }
            }
            Some("EOSE" | "CLOSED") => {
                let sub = parts.get(1).and_then(Value::as_str).unwrap_or("");
                if let Some(lookup) = self.lookups.iter_mut().find(|l| find_id(&l.code) == sub) {
                    lookup.done += 1;
                }
            }
            _ => {}
        }
    }

    fn event(&mut self, sub: &str, event: Event, now: u64) {
        if self.read.contains(&event.id) || !event.verify() {
            return;
        }
        self.read.insert(event.id);
        match (event.kind, event.tag("d")) {
            (KIND_APP, Some(PRESENCE)) => self.presence(&event),
            (KIND_APP, Some(PROFILE)) => self.found(sub, &event, now),
            (KIND_LETTER, _) if event.tag("p") == Some(&self.me.public().hex()) => {
                self.letter(&event, now);
            }
            _ => {}
        }
    }

    fn presence(&mut self, event: &Event) {
        let Some(key) = self.book.friend(&event.pubkey).and_then(|f| f.presence_key) else {
            return;
        };
        let Some(presence) = nip44::decrypt(&key, &event.content)
            .ok()
            .and_then(|text| Presence::from_json(&text))
        else {
            return;
        };
        if self
            .seen
            .get(&event.pubkey)
            .is_some_and(|s| s.at > event.created_at)
        {
            return;
        }
        let name = clean_name(&presence.name);
        if let Some(friend) = self.book.friend_mut(&event.pubkey) {
            if !name.is_empty() && friend.name != name {
                friend.name = name;
                self.save();
            }
        }
        self.seen.insert(
            event.pubkey,
            Seen {
                at: event.created_at,
                presence,
            },
        );
    }

    /// A profile a code typed asked for.
    fn found(&mut self, sub: &str, event: &Event, now: u64) {
        let Some(at) = self.lookups.iter().position(|l| find_id(&l.code) == sub) else {
            return;
        };
        // a profile whose code is not its key's is someone else claiming it
        let code = crate::code::parse(&crate::code::of(&event.pubkey));
        if event.tag("c") != code.as_deref() || code.as_deref() != Some(&self.lookups[at].code) {
            return;
        }
        let lookup = self.lookups.remove(at);
        self.broadcast(&json!(["CLOSE", find_id(&lookup.code)]));
        let name = serde_json::from_str::<Value>(&event.content)
            .ok()
            .and_then(|v| v.get("name")?.as_str().map(clean_name))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| crate::code::shown(&lookup.code));
        let key = event.pubkey;
        if key == self.me.public() {
            return self.tell(News::Added(Err(AddFail::Yourself)));
        }
        if self.book.friend(&key).is_some() {
            return self.tell(News::Added(Err(AddFail::Already)));
        }
        // they asked first: typing their code says yes
        if self.book.requests.iter().any(|r| r.key == key) {
            self.accept(key, now);
            return self.tell(News::Added(Ok(name)));
        }
        let letter = Letter::Request {
            name: self.settings.name.clone(),
            key: self.book.presence_key,
        };
        self.send_letter(&key, &letter, now);
        self.book.asked.retain(|a| a.key != key);
        self.book.asked.push(crate::book::Asked {
            key,
            name: name.clone(),
        });
        self.save();
        self.tell(News::Added(Ok(name)));
    }

    fn lookups_due(&mut self, now: u64) {
        let open = self
            .slots
            .iter()
            .filter(|s| s.link.is_some())
            .count()
            .max(1);
        let (due, kept): (Vec<Lookup>, Vec<Lookup>) = std::mem::take(&mut self.lookups)
            .into_iter()
            .partition(|l| now.saturating_sub(l.since) >= FIND_SECS || l.done >= open);
        self.lookups = kept;
        for lookup in due {
            self.broadcast(&json!(["CLOSE", find_id(&lookup.code)]));
            self.tell(News::Added(Err(AddFail::NotFound)));
        }
    }

    fn letter(&mut self, event: &Event, now: u64) {
        if event.created_at < self.book.since {
            return;
        }
        let Some(letter) = self
            .me
            .conversation_key(&event.pubkey)
            .and_then(|key| nip44::decrypt(&key, &event.content).ok())
            .and_then(|text| Letter::from_json(&text))
        else {
            return;
        };
        self.book.since = self.book.since.max(event.created_at);
        let from = event.pubkey;
        let friend = self.book.friend(&from).is_some();
        match letter {
            // a friend asking again lost their list: they are answered as before
            Letter::Request { name, key } if friend => {
                self.book.befriend(from, clean_name(&name), key);
                let answer = Letter::Accept {
                    name: self.settings.name.clone(),
                    key: self.book.presence_key,
                };
                self.send_letter(&from, &answer, now);
                self.friends_changed(now);
            }
            // both asked: each one's request is the other's answer
            Letter::Request { name, key } if self.book.asked.iter().any(|a| a.key == from) => {
                let name = clean_name(&name);
                self.book.befriend(from, name.clone(), key);
                let answer = Letter::Accept {
                    name: self.settings.name.clone(),
                    key: self.book.presence_key,
                };
                self.send_letter(&from, &answer, now);
                self.friends_changed(now);
                self.tell(News::Accepted { name });
            }
            Letter::Request { name, key } => {
                let name = clean_name(&name);
                self.book.requests.retain(|r| r.key != from);
                self.book.requests.push(crate::book::Request {
                    key: from,
                    name: name.clone(),
                    presence_key: key,
                });
                self.save();
                self.tell(News::Request { name });
            }
            Letter::Accept { name, key } => {
                let asked = self.book.asked.iter().any(|a| a.key == from);
                if !(asked || friend) {
                    return;
                }
                let name = clean_name(&name);
                self.book.befriend(from, name.clone(), key);
                self.friends_changed(now);
                if asked {
                    self.tell(News::Accepted { name });
                }
            }
            Letter::Key { key } => {
                if let Some(f) = self.book.friend_mut(&from) {
                    f.presence_key = Some(key);
                    self.save();
                }
            }
            Letter::Remove => {
                if self.book.forget(&from) {
                    self.seen.remove(&from);
                    if friend {
                        self.new_presence_key(now);
                    }
                    self.friends_changed(now);
                }
            }
            Letter::Invite(invite) if friend => {
                if now.saturating_sub(event.created_at) <= INVITE_SECS {
                    let name = self
                        .book
                        .friend(&from)
                        .map(|f| f.name.clone())
                        .unwrap_or_default();
                    self.tell(News::Invite { from, name, invite });
                }
            }
            Letter::Invite(_) => {}
        }
        self.save();
    }

    fn send_letter(&mut self, to: &PublicKey, letter: &Letter, now: u64) {
        let Some(key) = self.me.conversation_key(to) else {
            return;
        };
        let Ok(sealed) = nip44::encrypt(&key, &letter.to_json()) else {
            return;
        };
        let event = Event::signed(
            &self.me,
            now,
            KIND_LETTER,
            vec![tag("p", &to.hex())],
            sealed,
        );
        self.broadcast(&json!(["EVENT", event.to_json()]));
    }

    fn profile_event(&self, now: u64) -> Event {
        let code = crate::code::parse(&self.me.code()).unwrap_or_default();
        Event::signed(
            &self.me,
            now,
            KIND_APP,
            vec![tag("d", PROFILE), tag("c", &code)],
            json!({ "name": self.settings.name }).to_string(),
        )
    }

    fn publish_profile(&mut self, now: u64) {
        let event = self.profile_event(now);
        self.broadcast(&json!(["EVENT", event.to_json()]));
    }

    fn presence_event(&self, now: u64) -> Event {
        let shown = self.settings.show_online && !self.away;
        let presence = Presence {
            name: self.settings.name.clone(),
            online: shown,
            game: self
                .playing
                .game
                .clone()
                .filter(|_| shown && self.settings.show_game),
            room: self.playing.room.clone().filter(|_| shown),
        };
        let sealed = nip44::encrypt(&self.book.presence_key, &presence.to_json())
            .expect("a presence is never empty");
        Event::signed(&self.me, now, KIND_APP, vec![tag("d", PRESENCE)], sealed)
    }

    fn publish_presence(&mut self, now: u64) {
        if !self.connected() {
            return;
        }
        let event = self.presence_event(now);
        self.broadcast(&json!(["EVENT", event.to_json()]));
        self.sent_at = now;
        self.presence_due = false;
    }

    fn save(&self) {
        // a list that could not be kept is kept again with the next change
        let _ = self.book.save(&self.file);
    }

    fn tell(&self, news: News) {
        let _ = self.news.send(news);
    }

    fn snapshot(&self) -> Snapshot {
        let pending = |key: PublicKey, name: &str| Pending {
            key,
            name: name.to_string(),
        };
        Snapshot {
            friends: self
                .book
                .friends
                .iter()
                .map(|f| Friend {
                    key: f.key,
                    name: f.name.clone(),
                    seen: self.seen.get(&f.key).cloned(),
                })
                .collect(),
            requests: self
                .book
                .requests
                .iter()
                .map(|r| pending(r.key, &r.name))
                .collect(),
            asked: self
                .book
                .asked
                .iter()
                .map(|a| pending(a.key, &a.name))
                .collect(),
            connected: self.connected(),
        }
    }

    fn report(&mut self) {
        let snapshot = self.snapshot();
        if self.last_snapshot.as_ref() != Some(&snapshot) {
            self.tell(News::Snapshot(snapshot.clone()));
            self.last_snapshot = Some(snapshot);
        }
    }
}

fn find_id(code: &str) -> String {
    format!("find:{code}")
}
