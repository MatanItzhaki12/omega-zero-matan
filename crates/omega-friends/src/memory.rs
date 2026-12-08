//! A Nostr relay in memory, for the tests and for omega-zero run on a desktop: it keeps events,
//! replacing an addressable one (kinds 30000 to 39999) by its author's newer one under the same
//! `d`, answers `REQ` with what it holds and an `EOSE`, and passes each new event to every
//! subscription it matches, as NIP-01 has a relay do.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::event::Event;
use crate::relay::{Connect, Link};

#[derive(Default)]
struct Shared {
    events: Vec<Event>,
    /// Each link's subscriptions, by their ids, and the messages waiting for it.
    links: Vec<LinkState>,
    /// Links that are refused, as a relay that cannot be reached is.
    down: bool,
}

#[derive(Default)]
struct LinkState {
    subscriptions: HashMap<String, Vec<Value>>,
    inbox: VecDeque<Value>,
    closed: bool,
}

/// A relay in memory. Clones are the same relay.
#[derive(Clone, Default)]
pub struct MemoryRelay {
    shared: Arc<Mutex<Shared>>,
}

impl MemoryRelay {
    pub fn new() -> MemoryRelay {
        MemoryRelay::default()
    }

    /// Every event the relay holds.
    pub fn events(&self) -> Vec<Event> {
        self.lock().events.clone()
    }

    /// The relay refuses links while `down`, and drops those it has.
    pub fn set_down(&self, down: bool) {
        let mut shared = self.lock();
        shared.down = down;
        if down {
            for link in &mut shared.links {
                link.closed = true;
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Connect for MemoryRelay {
    fn connect(&self, _url: &str) -> io::Result<Box<dyn Link>> {
        let mut shared = self.lock();
        if shared.down {
            return Err(io::Error::new(io::ErrorKind::ConnectionRefused, "down"));
        }
        shared.links.push(LinkState::default());
        Ok(Box::new(MemoryLink {
            relay: self.clone(),
            at: shared.links.len() - 1,
        }))
    }
}

struct MemoryLink {
    relay: MemoryRelay,
    at: usize,
}

impl Link for MemoryLink {
    fn send(&mut self, message: &Value) -> io::Result<()> {
        let mut shared = self.relay.lock();
        if shared.links[self.at].closed {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "closed"));
        }
        let Some(parts) = message.as_array() else {
            return Ok(());
        };
        match parts.first().and_then(Value::as_str) {
            Some("EVENT") => {
                let Some(event) = parts.get(1).and_then(Event::from_json) else {
                    return Ok(());
                };
                let ok = event.verify();
                shared.links[self.at]
                    .inbox
                    .push_back(json!(["OK", event.id_hex(), ok, ""]));
                if ok {
                    store(&mut shared, event);
                }
            }
            Some("REQ") => {
                let Some(id) = parts.get(1).and_then(Value::as_str) else {
                    return Ok(());
                };
                let filters: Vec<Value> = parts[2..].to_vec();
                let mut found: Vec<&Event> = shared
                    .events
                    .iter()
                    .filter(|e| filters.iter().any(|f| matches(f, e)))
                    .collect();
                found.sort_by_key(|e| std::cmp::Reverse(e.created_at));
                let limit = filters
                    .iter()
                    .filter_map(|f| f.get("limit").and_then(Value::as_u64))
                    .max()
                    .map_or(usize::MAX, |l| l as usize);
                let answers: Vec<Value> = found
                    .into_iter()
                    .take(limit)
                    .map(|e| json!(["EVENT", id, e.to_json()]))
                    .collect();
                let link = &mut shared.links[self.at];
                link.inbox.extend(answers);
                link.inbox.push_back(json!(["EOSE", id]));
                link.subscriptions.insert(id.to_string(), filters);
            }
            Some("CLOSE") => {
                if let Some(id) = parts.get(1).and_then(Value::as_str) {
                    shared.links[self.at].subscriptions.remove(id);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn poll(&mut self) -> io::Result<Option<Value>> {
        let mut shared = self.relay.lock();
        let link = &mut shared.links[self.at];
        if link.closed {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "closed"));
        }
        Ok(link.inbox.pop_front())
    }
}

/// `event` kept, in place of the one it replaces, and sent to every subscription it matches.
fn store(shared: &mut Shared, event: Event) {
    if shared.events.iter().any(|e| e.id == event.id) {
        return;
    }
    if (30_000..40_000).contains(&event.kind) {
        let d = event.tag("d").unwrap_or("").to_string();
        let newer = shared.events.iter().any(|e| {
            e.kind == event.kind
                && e.pubkey == event.pubkey
                && e.tag("d").unwrap_or("") == d
                && e.created_at > event.created_at
        });
        if newer {
            return;
        }
        shared.events.retain(|e| {
            !(e.kind == event.kind && e.pubkey == event.pubkey && e.tag("d").unwrap_or("") == d)
        });
    }
    for link in &mut shared.links {
        for (id, filters) in &link.subscriptions {
            if filters.iter().any(|f| matches(f, &event)) {
                link.inbox.push_back(json!(["EVENT", id, event.to_json()]));
            }
        }
    }
    shared.events.push(event);
}

/// Whether `event` matches the NIP-01 `filter`.
fn matches(filter: &Value, event: &Event) -> bool {
    let Some(filter) = filter.as_object() else {
        return false;
    };
    let within = |field: &str, value: &str| {
        filter
            .get(field)
            .and_then(Value::as_array)
            .is_none_or(|list| list.iter().any(|v| v.as_str() == Some(value)))
    };
    if !within("ids", &event.id_hex()) || !within("authors", &event.pubkey.hex()) {
        return false;
    }
    if let Some(kinds) = filter.get("kinds").and_then(Value::as_array) {
        if !kinds
            .iter()
            .any(|k| k.as_u64() == Some(u64::from(event.kind)))
        {
            return false;
        }
    }
    if filter
        .get("since")
        .and_then(Value::as_u64)
        .is_some_and(|s| event.created_at < s)
    {
        return false;
    }
    if filter
        .get("until")
        .and_then(Value::as_u64)
        .is_some_and(|u| event.created_at > u)
    {
        return false;
    }
    filter.iter().all(|(field, wanted)| {
        let Some(name) = field.strip_prefix('#') else {
            return true;
        };
        let wanted = wanted.as_array().cloned().unwrap_or_default();
        event.tags.iter().any(|t| {
            t.first().map(String::as_str) == Some(name)
                && t.get(1)
                    .is_some_and(|v| wanted.iter().any(|w| w.as_str() == Some(v)))
        })
    })
}
