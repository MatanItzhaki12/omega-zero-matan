//! Settings › Gameplay › Game Hints: the AI service the in-game menu's Game Hint asks on the
//! handheld, its API key and model, kept in `Config/ai_keys.ini`, a reminder that Gemini's API
//! has a free tier, and the chat app the hint's QR code opens on a phone.
//!
//! A key can be typed on the keyboard, which takes one as long as any service's, or written in
//! the file from a computer: `gemini_key = ...`, `claude_key = ...` and so on, by the names
//! [`Provider::key`] gives.

use omega_input::Btn;

use crate::app::App;
use crate::hint::Chat;
use crate::hint_ai::Provider;
use crate::options::{OptionRow, Step};

impl App {
    /// The service picked, keyed or not.
    fn hint_ai_picked(&self) -> Option<Provider> {
        Provider::of(&self.state.hint_ai)
    }

    /// What a Game Hints row is set to.
    pub(crate) fn hints_text(&self, row: OptionRow) -> String {
        let keyed = |p: Provider| {
            self.root
                .as_deref()
                .map(|root| crate::hint_ai::keyed(root, p))
                .unwrap_or_default()
        };
        match row {
            OptionRow::HintAi => self
                .hint_ai_picked()
                .map_or("OFF", Provider::word)
                .to_string(),
            OptionRow::HintKey => match self.hint_ai_picked() {
                Some(p) if !keyed(p).key.is_empty() => "SET".to_string(),
                Some(_) => "NONE".to_string(),
                None => String::new(),
            },
            OptionRow::HintModel => match self.hint_ai_picked() {
                Some(p) => match keyed(p).model {
                    m if m.is_empty() => p.default_model().to_string(),
                    m => m,
                },
                None => String::new(),
            },
            OptionRow::HintFree => "GEMINI".to_string(),
            OptionRow::HintPhone => self.hint_chat().word().to_string(),
            _ => String::new(),
        }
    }

    /// What a Game Hints row's note says: where the picked service's keys are made.
    pub(crate) fn hints_note(&self, row: OptionRow) -> Option<String> {
        let picked = self.hint_ai_picked();
        Some(match row {
            OptionRow::HintKey => match picked {
                Some(Provider::Gemini) => "Free tier: a key from aistudio.google.com".to_string(),
                Some(p) => format!("A key from {}; Y clears it", p.keys_at()),
                None => "Pick an AI above first".to_string(),
            },
            OptionRow::HintModel => match picked {
                Some(_) => "A names another; Y goes back to this one".to_string(),
                None => "Pick an AI above first".to_string(),
            },
            _ => return None,
        })
    }

    /// Left or Right on a Game Hints row: the service or the chat app stepped on.
    pub(crate) fn change_hint_option(&mut self, row: OptionRow, right: bool) {
        match row {
            OptionRow::HintAi => {
                // off, then each service
                let all: Vec<Option<Provider>> = std::iter::once(None)
                    .chain(Provider::ALL.map(Some))
                    .collect();
                let at = all
                    .iter()
                    .position(|p| *p == self.hint_ai_picked())
                    .unwrap_or(0);
                let n = all.len();
                let to = all[if right {
                    (at + 1) % n
                } else {
                    (at + n - 1) % n
                }];
                self.state.hint_ai = to.map_or("", Provider::key).to_string();
            }
            OptionRow::HintPhone => {
                let all = Chat::ALL;
                let at = all.iter().position(|c| *c == self.hint_chat()).unwrap_or(0);
                let n = all.len();
                let to = all[if right {
                    (at + 1) % n
                } else {
                    (at + n - 1) % n
                }];
                self.state.hint_phone = to.key().to_string();
            }
            _ => return,
        }
        self.persist();
    }

    /// A or Y on a Game Hints row: the keyboard for the key or the model, either cleared, or
    /// Gemini picked from the free tier's row. `false` for a press it does not take.
    pub(crate) fn hints_press(&mut self, row: OptionRow, btn: Btn) -> bool {
        let picked = self.hint_ai_picked();
        let Some(root) = self.root.clone() else {
            return false;
        };
        match (row, btn, picked) {
            (OptionRow::HintFree, Btn::A, _) => {
                self.state.hint_ai = Provider::Gemini.key().to_string();
                self.persist();
            }
            (OptionRow::HintKey | OptionRow::HintModel, Btn::A | Btn::Y, None) => self.refuse(),
            (OptionRow::HintKey, Btn::A, Some(p)) => {
                let key = crate::hint_ai::keyed(&root, p).key;
                self.open_typing_for(Step::AiKey, key, p.name());
            }
            (OptionRow::HintModel, Btn::A, Some(p)) => {
                let model = crate::hint_ai::keyed(&root, p).model;
                self.open_typing_for(Step::AiModel, model, p.name());
            }
            (OptionRow::HintKey, Btn::Y, Some(p)) => self.keep_hint(p, "key", ""),
            (OptionRow::HintModel, Btn::Y, Some(p)) => self.keep_hint(p, "model", ""),
            _ => return false,
        }
        true
    }

    /// The key or the model typed, kept for the service picked.
    pub(crate) fn hint_typed(&mut self, step: Step, typed: &str) {
        let Some(p) = self.hint_ai_picked() else {
            return;
        };
        let what = match step {
            Step::AiKey => "key",
            _ => "model",
        };
        self.keep_hint(p, what, typed);
    }

    fn keep_hint(&mut self, provider: Provider, what: &str, value: &str) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if let Err(e) = crate::hint_ai::keep(&root, provider, what, value) {
            crate::log!("ai hint: could not keep the {what}: {e}");
            self.refuse();
        }
    }
}
