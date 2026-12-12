//! Game Hint's pages in the in-game menu (pause_menu.rs draws them): GAME HINT, with where the
//! player is, the next goal and the ones after it, and the ways to ask for more: ASK ON PHONE,
//! a QR code that opens a chat app with the question typed in, and AI HINT, the answer of an AI
//! service asked from the handheld with the player's own key.
//!
//! What the page says is read as it opens, not every frame, since reading it holds the
//! achievements client the game's thread checks each frame with.

use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use omega_input::{Action, Btn};

use crate::app::App;
use crate::hint::{next_goals, Chat, Hint, Qr, QR_MAX};
use crate::hint_ai::{Ask, Provider};
use crate::pause_menu::{PausePage, PauseRow};

/// How many lines of an answer AI HINT shows at once; Up and Down scroll the rest.
pub const ANSWER_LINES: usize = 12;

/// What asks a service: curl on the handheld, a stand-in in tests.
pub type Asker = Arc<dyn Fn(&Ask) -> Result<String, String> + Send + Sync>;

/// Where an Ask AI stands.
#[derive(Default)]
pub enum Answer {
    #[default]
    None,
    Asking(Provider, Receiver<Result<String, String>>),
    Answered(Provider, String),
    Failed(Provider, String),
}

/// Game Hint while the menu has it open.
pub struct HintState {
    /// What the page says, read as it opened.
    pub hint: Option<Hint>,
    /// The goals after the next are shown: A on After That.
    pub later: bool,
    /// The QR code ASK ON PHONE shows, and the chat it opens.
    pub qr: Option<(Chat, Qr)>,
    pub answer: Answer,
    /// How far AI HINT's answer is scrolled, in lines.
    pub scroll: usize,
    pub asker: Asker,
}

impl Default for HintState {
    fn default() -> Self {
        HintState {
            hint: None,
            later: false,
            qr: None,
            answer: Answer::None,
            scroll: 0,
            asker: Arc::new(crate::hint_ai::ask_with_curl),
        }
    }
}

impl App {
    /// Puts `asker` in place of curl for Ask AI: for tests, which must never send anything.
    pub fn use_hint_asker(
        &mut self,
        asker: impl Fn(&Ask) -> Result<String, String> + Send + Sync + 'static,
    ) {
        self.hint.asker = Arc::new(asker);
    }

    /// The AI service Settings › Gameplay › Game Hints picked, with its key, if it has one.
    pub fn hint_provider(&self) -> Option<(Provider, crate::hint_ai::Keyed)> {
        let provider = Provider::of(&self.state.hint_ai)?;
        let keyed = crate::hint_ai::keyed(self.root.as_deref()?, provider);
        (!keyed.key.is_empty()).then_some((provider, keyed))
    }

    /// The chat app Ask on Phone opens.
    pub fn hint_chat(&self) -> Chat {
        Chat::of(&self.state.hint_phone)
    }

    /// What Game Hint knows of the game, as its page opens.
    pub fn hint(&self) -> Option<&Hint> {
        self.hint.hint.as_ref()
    }

    /// Reads where the player is and what is next from RetroAchievements, for the page opening.
    pub(crate) fn read_hint(&mut self) {
        let Some(cart) = self.seated_cart() else {
            self.hint.hint = None;
            return;
        };
        let mut hint = Hint {
            // the file's name without its tags: a cart's header title is a code, as POKEMON EMER
            game: crate::label_sync::title(&cart.stem),
            system: cart.platform.name().to_string(),
            ..Hint::default()
        };
        if let Some(found) = self.achievements_found() {
            hint.game = found.title;
            hint.found = true;
            hint.place = omega_cheevos::rich_presence();
            let (goals, guessed, beaten) = next_goals(&omega_cheevos::story());
            hint.goals = goals;
            hint.guessed = guessed;
            hint.beaten = beaten;
        }
        self.hint.hint = Some(hint);
        self.hint.later = false;
    }

    /// The rows GAME HINT shows: Where, the next goal, After That while there are more, and
    /// the ways to ask: on the phone always, the handheld's AI once it has a key.
    pub(crate) fn hint_rows(&self) -> Vec<PauseRow> {
        let mut rows = vec![PauseRow::HintWhere, PauseRow::HintGoal];
        if self.hint().is_some_and(|h| h.goals.len() > 1) {
            rows.push(PauseRow::HintLater);
        }
        rows.push(PauseRow::HintPhone);
        if self.hint_provider().is_some() {
            rows.push(PauseRow::HintAi);
        }
        rows
    }

    /// A hint row's name: Ask AI by its service.
    pub(crate) fn hint_label(&self, row: PauseRow) -> Option<String> {
        match row {
            PauseRow::HintAi => self
                .hint_provider()
                .map(|(p, _)| format!("Ask {}", p.name())),
            PauseRow::HintPhone => Some(format!("Ask {} on Phone", self.hint_chat().name())),
            _ => None,
        }
    }

    pub(crate) fn hint_value(&self, row: PauseRow) -> Option<String> {
        match row {
            PauseRow::HintLater if !self.hint.later => Some("A SHOWS".to_string()),
            PauseRow::HintGoal if self.hint()?.guessed && !self.hint()?.goals.is_empty() => {
                Some("GUESS".to_string())
            }
            _ => None,
        }
    }

    /// What a hint row's note says: the place, the goals, or how the asking stands.
    pub(crate) fn hint_note(&self, row: PauseRow) -> Option<String> {
        let hint = self.hint();
        Some(match row {
            PauseRow::HintWhere => match hint {
                Some(Hint {
                    place: Some(place), ..
                }) => place.clone(),
                Some(h) if h.found => "This game's set does not say where you are".to_string(),
                _ if !self.state.cheevos => {
                    "Switch on RetroAchievements in Settings to see this".to_string()
                }
                _ if self.cheevos.signed_in.is_none() => {
                    "Sign in to RetroAchievements in Settings to see this".to_string()
                }
                _ => self.achievements_game().1,
            },
            PauseRow::HintGoal => match hint {
                Some(h) if h.beaten => "Every story goal is done: well played".to_string(),
                Some(h) => match h.goals.first() {
                    Some(g) => format!("{}: {}", g.title, g.description),
                    None if h.found => "No goals left in this game's set".to_string(),
                    None => "RetroAchievements knows this game's goals".to_string(),
                },
                None => String::new(),
            },
            PauseRow::HintLater => match (hint, self.hint.later) {
                (Some(h), true) => h
                    .goals
                    .iter()
                    .skip(1)
                    .map(|g| format!("{}: {}", g.title, g.description))
                    .collect::<Vec<_>>()
                    .join(" Then "),
                _ => "The goals after the next, kept hidden".to_string(),
            },
            PauseRow::HintPhone => "A QR code: your phone's chat app asks for you".to_string(),
            PauseRow::HintAi => "Sends the question and a screenshot".to_string(),
            _ => return None,
        })
    }

    /// The link Ask on Phone's QR code holds: the question in the chat's link, cut down to the
    /// game and the goal where the whole of it makes too big a code to read off the screen.
    pub fn phone_link(&self) -> Option<String> {
        let hint = self.hint()?;
        let chat = self.hint_chat();
        let whole = chat.link(&hint.question(false));
        if Qr::of(&whole).is_some_and(|q| q.size <= QR_MAX) {
            return Some(whole);
        }
        let short = Hint {
            place: None,
            ..hint.clone()
        };
        Some(chat.link(&short.question(false)))
    }

    /// A on a hint row: the goals after the next shown, the QR code, or the AI asked.
    pub(crate) fn choose_hint_row(&mut self, row: PauseRow) -> Option<PausePage> {
        match row {
            PauseRow::HintLater => {
                self.hint.later = true;
                None
            }
            PauseRow::HintPhone => {
                let chat = self.hint_chat();
                self.hint.qr = self
                    .phone_link()
                    .and_then(|link| Qr::of(&link))
                    .map(|qr| (chat, qr));
                match self.hint.qr {
                    Some(_) => Some(PausePage::HintPhone),
                    None => {
                        self.refuse();
                        None
                    }
                }
            }
            PauseRow::HintAi => {
                self.ask_ai();
                Some(PausePage::HintAnswer)
            }
            _ => None,
        }
    }

    /// Sends the question, with the screen as a picture, to the service Settings picked, on a
    /// thread of its own. An answer already come back is shown again rather than asked anew.
    fn ask_ai(&mut self) {
        self.hint.scroll = 0;
        if matches!(self.hint.answer, Answer::Asking(..) | Answer::Answered(..)) {
            return;
        }
        let (Some((provider, keyed)), Some(hint)) = (self.hint_provider(), self.hint().cloned())
        else {
            return;
        };
        let snapshot = self.snapshot.as_ref().and_then(|s| s.detached());
        let asker = self.hint.asker.clone();
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("omega-ai-hint".into())
            .spawn(move || {
                let picture = provider
                    .sees_pictures()
                    .then(|| snapshot.and_then(|s| s.thumb()))
                    .flatten();
                let ask = Ask {
                    provider,
                    key: keyed.key,
                    model: keyed.model,
                    question: hint.question(picture.is_some()),
                    picture,
                };
                let _ = tx.send(asker(&ask));
            });
        self.hint.answer = match spawned {
            Ok(_) => Answer::Asking(provider, rx),
            Err(e) => Answer::Failed(provider, format!("No thread to ask on: {e}")),
        };
    }

    /// An answer come back, taken in each frame while it is asked.
    pub(crate) fn tick_hint(&mut self) {
        let Answer::Asking(provider, rx) = &self.hint.answer else {
            return;
        };
        let provider = *provider;
        self.hint.answer = match rx.try_recv() {
            Ok(Ok(text)) => Answer::Answered(provider, text),
            Ok(Err(why)) => {
                crate::log!("ai hint: {}: {why}", provider.name());
                Answer::Failed(provider, why)
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Answer::Failed(provider, "The question was lost".to_string())
            }
        };
    }

    /// What AI HINT says: the answer, or how the asking stands.
    pub fn hint_answer_text(&self) -> String {
        match &self.hint.answer {
            Answer::None => String::new(),
            Answer::Asking(p, _) => format!("Asking {}...", p.name()),
            Answer::Answered(_, text) => text.clone(),
            Answer::Failed(p, why) => format!("{} could not answer: {why}", p.name()),
        }
    }

    /// The menu closed or the game changed: the hint is read afresh next time, and a question
    /// still out is let go.
    pub(crate) fn forget_hint(&mut self) {
        self.hint.hint = None;
        self.hint.qr = None;
        self.hint.answer = Answer::None;
        self.hint.later = false;
        self.hint.scroll = 0;
    }

    /// Up and Down on AI HINT scroll its answer, `lines` long as the panel wraps it.
    pub(crate) fn scroll_hint(&mut self, action: Action, lines: usize) {
        let last = lines.saturating_sub(ANSWER_LINES);
        match action {
            Action::GbaDown(Btn::Up) => self.hint.scroll = self.hint.scroll.saturating_sub(1),
            Action::GbaDown(Btn::Down) => self.hint.scroll = (self.hint.scroll + 1).min(last),
            _ => {}
        }
    }
}
