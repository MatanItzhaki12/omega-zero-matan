//! Two handhelds and a relay in memory: a code typed on one finds the other, the request is
//! accepted, each sees the other online and what they play, an invite arrives, and removing a
//! friend takes them off both lists and out of what the other can read.

use std::sync::mpsc::{channel, Receiver, Sender};

use omega_friends::memory::MemoryRelay;
use omega_friends::service::Worker;
use omega_friends::{AddFail, Command, Game, Invite, News, Playing, Room, Settings, Snapshot};

const T0: u64 = 1_800_000_000;

struct Handheld {
    worker: Worker,
    commands: Sender<Command>,
    news: Receiver<News>,
    heard: Vec<News>,
    _dir: tempfile::TempDir,
}

impl Handheld {
    fn new(relay: &MemoryRelay, name: &str) -> Handheld {
        let dir = tempfile::tempdir().unwrap();
        let (commands, inbox) = channel();
        let (outbox, news) = channel();
        let settings = Settings {
            name: name.into(),
            show_online: true,
            show_game: true,
        };
        let worker = Worker::open(
            dir.path(),
            settings,
            vec!["wss://one".into(), "wss://two".into()],
            Box::new(relay.clone()),
            inbox,
            outbox,
            T0,
        )
        .unwrap();
        commands.send(Command::Network(true)).unwrap();
        Handheld {
            worker,
            commands,
            news,
            heard: Vec::new(),
            _dir: dir,
        }
    }

    fn send(&self, command: Command) {
        self.commands.send(command).unwrap();
    }

    fn step(&mut self, now: u64) {
        self.worker.step(now);
        self.heard.extend(self.news.try_iter());
    }

    fn snapshot(&self) -> Snapshot {
        self.heard
            .iter()
            .rev()
            .find_map(|n| match n {
                News::Snapshot(s) => Some(s.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn took(&mut self, wanted: impl Fn(&News) -> bool) -> bool {
        let at = self.heard.iter().position(wanted);
        at.map(|at| self.heard.remove(at)).is_some()
    }
}

/// Both handhelds stepped together a few times at `now`, as their threads would.
fn settle(a: &mut Handheld, b: &mut Handheld, now: u64) {
    for _ in 0..6 {
        a.step(now);
        b.step(now);
    }
}

fn befriended(relay: &MemoryRelay) -> (Handheld, Handheld) {
    let mut dana = Handheld::new(relay, "Dana");
    let mut sam = Handheld::new(relay, "Sam");
    settle(&mut dana, &mut sam, T0);
    dana.send(Command::Add(sam.worker.code().to_lowercase()));
    settle(&mut dana, &mut sam, T0 + 1);
    assert!(dana.took(|n| *n == News::Added(Ok("Sam".into()))));
    assert!(sam.took(|n| *n
        == News::Request {
            name: "Dana".into()
        }));
    let request = sam.snapshot().requests[0].key;
    sam.send(Command::Accept(request));
    settle(&mut dana, &mut sam, T0 + 5);
    assert!(dana.took(|n| *n == News::Accepted { name: "Sam".into() }));
    (dana, sam)
}

#[test]
fn a_code_typed_on_one_handheld_makes_friends_of_both() {
    let relay = MemoryRelay::new();
    let (dana, sam) = befriended(&relay);
    let (d, s) = (dana.snapshot(), sam.snapshot());
    assert_eq!(d.friends.len(), 1);
    assert_eq!(d.friends[0].name, "Sam");
    assert!(d.asked.is_empty());
    assert_eq!(s.friends[0].name, "Dana");
    assert!(s.requests.is_empty());
    // each sees the other online
    assert!(d.friends[0].online(T0 + 5));
    assert!(s.friends[0].online(T0 + 5));
}

#[test]
fn friends_see_the_game_played_and_an_invite_arrives() {
    let relay = MemoryRelay::new();
    let (mut dana, mut sam) = befriended(&relay);
    let emerald = Game {
        title: "Pokémon Emerald".into(),
        system: "gba".into(),
    };
    let room = Room {
        nick: "Dana".into(),
        password: "x7".into(),
    };
    dana.send(Command::Playing(Playing {
        game: Some(emerald.clone()),
        room: Some(room.clone()),
    }));
    settle(&mut dana, &mut sam, T0 + 20);
    let friend = &sam.snapshot().friends[0];
    assert_eq!(friend.game(T0 + 20), Some(&emerald));
    assert_eq!(friend.room(T0 + 20), Some(&room));
    // long after a presence with no heartbeat since, a friend is offline
    assert!(!friend.online(T0 + 20 + omega_friends::service::ONLINE_SECS + 1));

    let dana_key = sam.snapshot().friends[0].key;
    let sam_key = dana.snapshot().friends[0].key;
    let invite = Invite {
        game: emerald,
        room,
    };
    dana.send(Command::Invite(sam_key, invite.clone()));
    settle(&mut dana, &mut sam, T0 + 21);
    assert!(sam.took(|n| *n
        == News::Invite {
            from: dana_key,
            name: "Dana".into(),
            invite: invite.clone(),
        }));
}

#[test]
fn hiding_the_game_or_going_away_shows_less() {
    let relay = MemoryRelay::new();
    let (mut dana, mut sam) = befriended(&relay);
    dana.send(Command::Settings(Settings {
        name: "Dana".into(),
        show_online: true,
        show_game: false,
    }));
    dana.send(Command::Playing(Playing {
        game: Some(Game {
            title: "Tetris".into(),
            system: "gb".into(),
        }),
        room: None,
    }));
    settle(&mut dana, &mut sam, T0 + 30);
    let friend = sam.snapshot().friends[0].clone();
    assert!(friend.online(T0 + 30));
    assert_eq!(friend.game(T0 + 30), None);
    dana.send(Command::Away(true));
    settle(&mut dana, &mut sam, T0 + 31);
    assert!(!sam.snapshot().friends[0].online(T0 + 31));
}

#[test]
fn removing_a_friend_takes_them_off_both_lists() {
    let relay = MemoryRelay::new();
    let (mut dana, mut sam) = befriended(&relay);
    let sam_key = dana.snapshot().friends[0].key;
    dana.send(Command::Remove(sam_key));
    settle(&mut dana, &mut sam, T0 + 40);
    assert!(dana.snapshot().friends.is_empty());
    assert!(sam.snapshot().friends.is_empty());
    // Dana's presence is sealed with a key Sam no longer has
    dana.send(Command::Playing(Playing {
        game: Some(Game {
            title: "Tetris".into(),
            system: "gb".into(),
        }),
        room: None,
    }));
    settle(&mut dana, &mut sam, T0 + 50);
    assert!(sam.snapshot().friends.is_empty());
}

#[test]
fn a_code_no_one_has_or_ones_own_is_said_so() {
    let relay = MemoryRelay::new();
    let mut dana = Handheld::new(&relay, "Dana");
    let mut sam = Handheld::new(&relay, "Sam");
    settle(&mut dana, &mut sam, T0);
    dana.send(Command::Add("00000-00000".into()));
    dana.send(Command::Add(dana.worker.code()));
    dana.send(Command::Add("short".into()));
    settle(&mut dana, &mut sam, T0 + 1);
    assert!(dana.took(|n| *n == News::Added(Err(AddFail::Yourself))));
    assert!(dana.took(|n| *n == News::Added(Err(AddFail::BadCode))));
    // every relay said it had nothing
    assert!(dana.took(|n| *n == News::Added(Err(AddFail::NotFound))));
}

#[test]
fn with_no_relay_a_code_cannot_be_looked_for_and_a_relay_back_is_used_again() {
    let relay = MemoryRelay::new();
    relay.set_down(true);
    let mut dana = Handheld::new(&relay, "Dana");
    dana.step(T0);
    dana.send(Command::Add("00000-00000".into()));
    dana.step(T0);
    assert!(dana.took(|n| *n == News::Added(Err(AddFail::Offline))));
    assert!(!dana.snapshot().connected);
    relay.set_down(false);
    dana.step(T0 + 400);
    assert!(dana.snapshot().connected);
}

#[test]
fn letters_read_before_are_not_read_again_after_a_restart() {
    let relay = MemoryRelay::new();
    let (dana, mut sam) = befriended(&relay);
    drop(dana);
    // Sam starts again on the same card: the request accepted is not asked again
    sam.heard.clear();
    for _ in 0..3 {
        sam.step(T0 + 60);
    }
    assert!(!sam.heard.iter().any(|n| matches!(n, News::Request { .. })));
}
