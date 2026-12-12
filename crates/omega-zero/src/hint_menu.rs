//! Game Hint's pages in the in-game menu (pause_menu.rs draws them): GAME HINT, with where the
//! player is, the next goal and the ones after it, and the ways to ask for more: ASK ON PHONE,
//! a QR code that opens a chat app with the question typed in, and AI HINT, the answer of an AI
//! service asked from the handheld with the player's own key.
//!
//! Left and Right on Ask on Phone pick the chat app, and on Ask AI the service, as Settings ›
//! Gameplay › Game Hints does; Ask AI stands faint, saying where its key goes, while the service
//! has none. A on Next Goal marks it done, for a save further on than the account, and Y takes
//! the last mark back.
//!
//! What the page says is read as it opens, not every frame, since reading it holds the
//! achievements client the game's thread checks each frame with.

use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use omega_input::{Action, Btn};

use crate::app::App;
use crate::hint::{next_goals, Chat, Hint, Qr, QR_MAX};
use crate::hint_ai::{Ask, Provider};
use crate::hint_settings::stepped;
use crate::pause_menu::{PausePage, PauseRow};

/// How many lines of an answer AI HINT shows at once; Up and Down scroll the rest.
pub const ANSWER_LINES: usize = 12;

/// The goals each game's player marked done, under `Config/`: `gba/<stem> = 1234,5678`, the ids
/// in the order they were marked.
pub const DONE_FILE: &str = "hint_done.ini";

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
    /// The set's achievements as they were read, which the goals are worked out from again as
    /// one is marked done.
    pub steps: Vec<omega_cheevos::Step>,
    /// The goals after the next are shown: A on After That.
    pub later: bool,
    /// The QR code ASK ON PHONE shows, and the chat it opens.
    pub qr: Option<(Chat, Qr)>,
    pub answer: Answer,
    /// How far AI HINT's answer is scrolled, in lines.
    pub scroll: usize,
    pub asker: Asker,
    /// A game's title and achievements in place of RetroAchievements': for tests, which load
    /// no set.
    pub story: Option<(String, Vec<omega_cheevos::Step>)>,
}

impl Default for HintState {
    fn default() -> Self {
        HintState {
            hint: None,
            steps: Vec::new(),
            later: false,
            qr: None,
            answer: Answer::None,
            scroll: 0,
            asker: Arc::new(crate::hint_ai::ask_with_curl),
            story: None,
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

    /// Puts `title` and its `steps` in place of RetroAchievements' game: for tests.
    pub fn use_hint_story(&mut self, title: &str, steps: Vec<omega_cheevos::Step>) {
        self.hint.story = Some((title.to_string(), steps));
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
        self.hint.steps.clear();
        if let Some((title, steps)) = self.hint.story.clone() {
            hint.game = title;
            hint.found = true;
            self.hint.steps = steps;
        } else if let Some(found) = self.achievements_found() {
            hint.game = found.title;
            hint.found = true;
            hint.place = omega_cheevos::rich_presence();
            self.hint.steps = omega_cheevos::story();
        }
        if hint.found {
            hint.marked = self.marked_goals();
        }
        self.hint.hint = Some(hint);
        self.hint.later = false;
        self.work_out_goals();
    }

    /// The goals again from the set read and the marks.
    fn work_out_goals(&mut self) {
        let Some(hint) = &mut self.hint.hint else {
            return;
        };
        if !hint.found {
            return;
        }
        let (goals, guessed, beaten) = next_goals(&self.hint.steps, &hint.marked);
        hint.goals = goals;
        hint.guessed = guessed;
        hint.beaten = beaten;
    }

    /// The game in play's line in the marks file.
    fn marks_key(&self) -> Option<String> {
        let cart = self.seated_cart()?;
        Some(crate::play_log::key(cart.platform, &cart.stem))
    }

    /// The goals marked done for the game in play, the oldest first.
    fn marked_goals(&self) -> Vec<u32> {
        let (Some(root), Some(key)) = (self.root.as_deref(), self.marks_key()) else {
            return Vec::new();
        };
        omega_store::ini::value(&root.join("Config"), DONE_FILE, &key)
            .unwrap_or_default()
            .split(',')
            .filter_map(|id| id.trim().parse().ok())
            .collect()
    }

    /// A on Next Goal: it is done, and the goal after it named. Y: the last mark taken back.
    fn mark_goal(&mut self, done: bool) {
        let Some(hint) = &mut self.hint.hint else {
            return self.refuse();
        };
        let changed = match done {
            true => hint.goals.first().map(|g| hint.marked.push(g.id)),
            false => hint.marked.pop().map(drop),
        };
        if changed.is_none() {
            return self.refuse();
        }
        let marked = hint.marked.clone();
        self.work_out_goals();
        self.hint.later = false;
        // the answer was to the goal before
        self.hint.answer = Answer::None;
        let (Some(root), Some(key)) = (self.root.clone(), self.marks_key()) else {
            return;
        };
        let config = root.join("Config");
        let kept = match marked.is_empty() {
            true => omega_store::ini::remove(&config, DONE_FILE, &key),
            false => {
                let ids: Vec<String> = marked.iter().map(u32::to_string).collect();
                std::fs::create_dir_all(&config).and_then(|()| {
                    omega_store::ini::write(&config, DONE_FILE, &key, &ids.join(","))
                })
            }
        };
        if let Err(e) = kept {
            crate::log!("hint: could not keep the goals marked done: {e}");
        }
    }

    /// The rows GAME HINT shows: Where; the next goal, and After That while there are more,
    /// for a game RetroAchievements knows; and the ways to ask, Ask AI faint without a key.
    pub(crate) fn hint_rows(&self) -> Vec<PauseRow> {
        let mut rows = vec![PauseRow::HintWhere];
        if let Some(hint) = self.hint().filter(|h| h.found) {
            rows.push(PauseRow::HintGoal);
            if hint.goals.len() > 1 {
                rows.push(PauseRow::HintLater);
            }
        }
        rows.extend([PauseRow::HintPhone, PauseRow::HintAi]);
        rows
    }

    /// Ask AI stands faint while the service picked has no key, or none is picked.
    pub(crate) fn hint_dim(&self, row: PauseRow) -> bool {
        row == PauseRow::HintAi && self.hint_provider().is_none()
    }

    pub(crate) fn hint_value(&self, row: PauseRow) -> Option<String> {
        match row {
            PauseRow::HintLater if !self.hint.later => Some("A SHOWS".to_string()),
            PauseRow::HintGoal if self.hint()?.guessed && !self.hint()?.goals.is_empty() => {
                Some("GUESS".to_string())
            }
            PauseRow::HintPhone => Some(self.hint_chat().word().to_string()),
            PauseRow::HintAi => Some(
                Provider::of(&self.state.hint_ai)
                    .map_or("NONE", Provider::word)
                    .to_string(),
            ),
            _ => None,
        }
    }

    /// Left or Right on Ask on Phone or Ask AI: the chat app or the service stepped on, kept
    /// as Settings keeps it. An answer from the service before is let go.
    pub(crate) fn change_hint_row(&mut self, row: PauseRow, right: bool) {
        match row {
            PauseRow::HintPhone => {
                let to = stepped(&Chat::ALL, Some(self.hint_chat()), right);
                self.state.hint_phone = to.key().to_string();
            }
            PauseRow::HintAi => {
                let to = stepped(&Provider::ALL, Provider::of(&self.state.hint_ai), right);
                self.state.hint_ai = to.key().to_string();
                if !matches!(self.hint.answer, Answer::Asking(..)) {
                    self.hint.answer = Answer::None;
                }
            }
            _ => return,
        }
        self.persist();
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
            PauseRow::HintGoal => {
                let undo = match hint.is_some_and(|h| !h.marked.is_empty()) {
                    true => " Y takes the last mark back.",
                    false => "",
                };
                match hint {
                    Some(h) if h.beaten => format!("Every story goal is done: well played.{undo}"),
                    Some(h) => match h.goals.first() {
                        Some(g) => format!(
                            "{}: {}. Done already? A marks it.{undo}",
                            g.title,
                            g.description.trim_end_matches('.')
                        ),
                        None => format!("No goals left in this game's set.{undo}"),
                    },
                    None => String::new(),
                }
            }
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
            PauseRow::HintPhone if hint.is_some_and(|h| h.found) => {
                "A QR code: your phone's chat app asks for you. Left and Right pick the app"
                    .to_string()
            }
            PauseRow::HintPhone => {
                "Your phone is told only the game's name: Ask AI sees your screen".to_string()
            }
            PauseRow::HintAi => match (Provider::of(&self.state.hint_ai), self.hint_provider()) {
                (None, _) => "Left and Right pick an AI; its API key goes in Settings › Gameplay \
                              › Game Hints"
                    .to_string(),
                (Some(p), None) => format!(
                    "No {} API key: add one in Settings › Gameplay › Game Hints{}",
                    p.name(),
                    match p {
                        Provider::Gemini => " (free tier)",
                        _ => "",
                    }
                ),
                (Some(p), Some(_)) if !p.sees_pictures() => {
                    format!("Sends the question; {} reads no screenshot", p.name())
                }
                (Some(_), Some(_)) => "Sends the question and a screenshot".to_string(),
            },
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

    /// A on a hint row: the goal marked done, the goals after the next shown, the QR code, or
    /// the AI asked, which a service with no key refuses. The page it opens, if one.
    pub(crate) fn choose_hint_row(&mut self, row: PauseRow) -> Option<PausePage> {
        match row {
            PauseRow::HintGoal => {
                self.mark_goal(true);
                None
            }
            PauseRow::HintAi if self.hint_provider().is_none() => {
                self.refuse();
                None
            }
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
        self.hint.steps.clear();
        self.hint.qr = None;
        self.hint.answer = Answer::None;
        self.hint.later = false;
        self.hint.scroll = 0;
    }

    /// Y on Next Goal: the last goal marked done taken back.
    pub(crate) fn unmark_goal(&mut self) {
        self.mark_goal(false);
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
