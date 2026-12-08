//! What is worth a toast as friends' presence changes: a friend coming online, or starting a
//! game. Each friend gets one toast in [`COOLDOWN_SECS`] at most, so a friend whose Wi-Fi drops
//! and comes back again and again does not fill the screen; the first list heard, at boot or as
//! friends are switched on, sets where things stand without a toast for everyone online.

use std::collections::HashMap;

use crate::identity::PublicKey;
use crate::service::Friend;

/// The least time between two toasts about one friend.
pub const COOLDOWN_SECS: u64 = 5 * 60;

/// A change worth telling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Online { name: String },
    Playing { name: String, game: String },
}

#[derive(Clone, Default)]
struct Was {
    online: bool,
    game: Option<String>,
    told_at: Option<u64>,
}

/// Friends as they were when last looked at, and when each was last told of.
#[derive(Default)]
pub struct Notices {
    was: HashMap<PublicKey, Was>,
    started: bool,
}

impl Notices {
    pub fn new() -> Notices {
        Notices::default()
    }

    /// What changed since `friends` were last looked at, worth a toast at `now`.
    pub fn see(&mut self, friends: &[Friend], now: u64) -> Vec<Notice> {
        let mut out = Vec::new();
        let first = !self.started;
        self.started = true;
        for friend in friends {
            let online = friend.online(now);
            let game = friend.game(now).map(|g| g.title.clone());
            let was = self.was.entry(friend.key).or_default();
            let notice = match (online, &game) {
                _ if first => None,
                (true, Some(title)) if was.game.as_ref() != Some(title) => Some(Notice::Playing {
                    name: friend.name.clone(),
                    game: title.clone(),
                }),
                (true, _) if !was.online => Some(Notice::Online {
                    name: friend.name.clone(),
                }),
                _ => None,
            };
            was.online = online;
            was.game = game;
            let rested = was
                .told_at
                .is_none_or(|at| now.saturating_sub(at) >= COOLDOWN_SECS);
            if let (Some(notice), true) = (notice, rested) {
                was.told_at = Some(now);
                out.push(notice);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Game, Presence};
    use crate::service::Seen;

    fn friend(key: PublicKey, at: u64, online: bool, game: Option<&str>) -> Friend {
        Friend {
            key,
            name: "Dana".into(),
            seen: Some(Seen {
                at,
                presence: Presence {
                    name: "Dana".into(),
                    online,
                    game: game.map(|t| Game {
                        title: t.into(),
                        system: "gba".into(),
                    }),
                    room: None,
                },
            }),
        }
    }

    #[test]
    fn a_friend_coming_online_or_starting_a_game_is_told_once_a_while() {
        let key = crate::identity::Identity::generate().public();
        let mut notices = Notices::new();
        assert!(notices.see(&[friend(key, 0, false, None)], 0).is_empty());
        assert_eq!(
            notices.see(&[friend(key, 10, true, None)], 10),
            [Notice::Online {
                name: "Dana".into()
            }]
        );
        // a game started within the cooldown waits; once it has passed, the next is told
        assert!(notices
            .see(&[friend(key, 20, true, Some("Tetris"))], 20)
            .is_empty());
        let later = 10 + COOLDOWN_SECS;
        assert_eq!(
            notices.see(&[friend(key, later, true, Some("Pokémon Emerald"))], later),
            [Notice::Playing {
                name: "Dana".into(),
                game: "Pokémon Emerald".into()
            }]
        );
    }

    #[test]
    fn those_online_at_the_start_are_not_told() {
        let key = crate::identity::Identity::generate().public();
        let mut notices = Notices::new();
        assert!(notices
            .see(&[friend(key, 0, true, Some("Tetris"))], 0)
            .is_empty());
        assert!(notices
            .see(&[friend(key, 5, true, Some("Tetris"))], 5)
            .is_empty());
    }
}
