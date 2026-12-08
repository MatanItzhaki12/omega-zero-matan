//! omega-zero's friends: who is online and what they play, friend requests by a short code, and
//! invites to play together, with no server of omega-zero's own. Everything travels over public
//! Nostr relays, signed by each handheld's own key; what only friends should read is sealed with
//! NIP-44.
//!
//! - [`identity`]: the handheld's key, and [`code`] its friend code.
//! - [`event`] and [`nip44`]: Nostr's signed events and sealed messages.
//! - [`message`]: what friends tell each other inside them.
//! - [`book`]: the friends list kept on the card.
//! - [`relay`]: the WebSocket to a relay; [`memory`] a relay in memory for tests and desktops.
//! - [`service`]: the thread that does it all; [`notice`] what is worth a toast.

pub mod book;
pub mod code;
pub mod event;
pub mod identity;
pub mod memory;
pub mod message;
pub mod nip44;
pub mod notice;
pub mod relay;
pub mod service;

pub use identity::PublicKey;
pub use message::{Game, Invite, Presence, Room};
pub use notice::{Notice, Notices};
pub use service::{AddFail, Command, Friend, Friends, News, Pending, Playing, Settings, Snapshot};
