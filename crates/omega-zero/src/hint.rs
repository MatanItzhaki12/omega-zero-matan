//! Game Hint, in the in-game menu: where the player is and what the game wants of them next,
//! from what RetroAchievements already knows of the game, with no AI and nothing sent.
//!
//! RetroAchievements gives two things. A game's rich presence reads its memory into a line such
//! as "Route 110, 4 badges", the status its site shows while someone plays. And a set marks the
//! achievements that follow the story as progression and the one for beating the game as its
//! win, so the first of those not yet unlocked is the next story goal. A set that marks none is
//! read in its own order instead, the first achievement still locked taken for the next goal,
//! which is rougher and said to be.
//!
//! An account knows only what was unlocked while it watched, so a save played without it is
//! further on than its achievements. The player marks the goals behind them as done (A on Next
//! Goal), kept for each game in `Config/hint_done.ini`, and the goals after those are named.
//!
//! The same words make the question Ask on Phone puts in a chat app through a QR code
//! ([`Chat::link`]), and Ask AI sends to an AI service with a screenshot (hint_ai.rs).

use std::fmt::Write as _;

use omega_cheevos::{Kind, Step};

/// How many goals the page names: the next, then the two after it, which it keeps hidden until
/// asked for.
pub const GOALS: usize = 3;

/// A goal of the game, from one of its achievements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    /// The achievement's id, by which it is marked done.
    pub id: u32,
    pub title: String,
    pub description: String,
}

/// What Game Hint knows of the game in play, read as its page opens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hint {
    /// The game's name: RetroAchievements' title for it, or the cart file's without its tags.
    pub game: String,
    /// Its system, in full: "Game Boy Advance".
    pub system: String,
    /// The rich presence line, where the game has one.
    pub place: Option<String>,
    /// The next goals, the next first.
    pub goals: Vec<Goal>,
    /// The goals are the set's locked achievements in its order, not marked story steps.
    pub guessed: bool,
    /// Every story goal is unlocked: the game is beaten.
    pub beaten: bool,
    /// RetroAchievements knows the game: its achievements were read.
    pub found: bool,
    /// The goals the player marked done, which the account has not unlocked: the oldest first.
    pub marked: Vec<u32>,
}

/// The next goals among a set's achievements, in its order: its story steps not yet done, the
/// win after the progression ones; or, for a set that marks no story, its locked ones. A step is
/// done once unlocked or `marked` by the player. And whether they are guessed so, and whether
/// the story is all done.
pub fn next_goals(steps: &[Step], marked: &[u32]) -> (Vec<Goal>, bool, bool) {
    let done = |s: &Step| s.unlocked || marked.contains(&s.id);
    let story: Vec<&Step> = steps
        .iter()
        .filter(|s| s.kind == Kind::Progression)
        .chain(steps.iter().filter(|s| s.kind == Kind::Win))
        .collect();
    let goal = |s: &&Step| Goal {
        id: s.id,
        title: s.title.clone(),
        description: s.description.clone(),
    };
    if story.is_empty() {
        let goals = steps
            .iter()
            .filter(|s| !done(s))
            .take(GOALS)
            .map(|s| goal(&s))
            .collect();
        return (goals, true, false);
    }
    let goals: Vec<Goal> = story
        .iter()
        .filter(|s| !done(s))
        .take(GOALS)
        .map(goal)
        .collect();
    let beaten = goals.is_empty();
    (goals, false, beaten)
}

impl Hint {
    /// The question for an AI: the game, where the player is and the next goal, asking for a
    /// short hint. `picture` says a screenshot comes with it.
    pub fn question(&self, picture: bool) -> String {
        let mut q = format!("I'm playing {} on the {}.", self.game, self.system);
        if let Some(place) = &self.place {
            let _ = write!(q, " Right now: {place}.");
        }
        match self.goals.first() {
            Some(g) if !self.guessed => {
                let _ = write!(
                    q,
                    " My next story goal is \"{}\": {}.",
                    g.title,
                    g.description.trim_end_matches('.')
                );
            }
            _ if self.beaten => q.push_str(" I've finished the main story."),
            _ => {}
        }
        if picture {
            q.push_str(" A screenshot of my screen is attached.");
        }
        q.push_str(
            " Where should I go and what should I do next? Give a short hint, under 80 words, \
             without spoiling the story.",
        );
        q
    }
}

/// The chat apps Ask on Phone can open with the question typed in, by their links that take one.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Chat {
    ChatGpt,
    Claude,
    /// Google's AI Mode, made with Gemini: the Gemini app's own link takes no question.
    Google,
    Perplexity,
    Grok,
    Copilot,
}

impl Chat {
    pub const ALL: [Chat; 6] = [
        Chat::ChatGpt,
        Chat::Claude,
        Chat::Google,
        Chat::Perplexity,
        Chat::Grok,
        Chat::Copilot,
    ];

    /// The name the state keeps it by.
    pub fn key(self) -> &'static str {
        match self {
            Chat::ChatGpt => "chatgpt",
            Chat::Claude => "claude",
            Chat::Google => "google",
            Chat::Perplexity => "perplexity",
            Chat::Grok => "grok",
            Chat::Copilot => "copilot",
        }
    }

    /// The chat kept as `key`; ChatGPT for one not known.
    pub fn of(key: &str) -> Chat {
        Chat::ALL
            .into_iter()
            .find(|c| c.key() == key)
            .unwrap_or(Chat::ChatGpt)
    }

    /// Its name, as Settings prints it.
    pub fn word(self) -> &'static str {
        match self {
            Chat::ChatGpt => "CHATGPT",
            Chat::Claude => "CLAUDE",
            Chat::Google => "GOOGLE AI",
            Chat::Perplexity => "PERPLEXITY",
            Chat::Grok => "GROK",
            Chat::Copilot => "COPILOT",
        }
    }

    /// Its name in a sentence.
    pub fn name(self) -> &'static str {
        match self {
            Chat::ChatGpt => "ChatGPT",
            Chat::Claude => "Claude",
            Chat::Google => "Google AI",
            Chat::Perplexity => "Perplexity",
            Chat::Grok => "Grok",
            Chat::Copilot => "Copilot",
        }
    }

    /// The link that opens the chat with `question` typed in.
    pub fn link(self, question: &str) -> String {
        let at = match self {
            Chat::ChatGpt => "https://chatgpt.com/?q=",
            Chat::Claude => "https://claude.ai/new?q=",
            Chat::Google => "https://www.google.com/search?udm=50&q=",
            Chat::Perplexity => "https://www.perplexity.ai/search?q=",
            Chat::Grok => "https://grok.com/?q=",
            Chat::Copilot => "https://copilot.microsoft.com/?q=",
        };
        format!("{at}{}", percent(question))
    }
}

/// `text` encoded for a link's query, as a form encodes it: a space as a plus, which keeps the
/// QR code small, and all else but the unreserved characters percent-encoded.
pub fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            b => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// The most modules across a QR code the page draws at two art pixels each: a link longer
/// than that makes is cut down to the game and the goal (`App::phone_link`).
pub const QR_MAX: u32 = 77;

/// A QR code's modules, row by row from the top left: `true` is dark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Qr {
    pub size: u32,
    pub dark: Vec<bool>,
}

impl Qr {
    /// `text` as a QR code, at the lowest error correction, which keeps the code smallest for a
    /// screen read up close; none for text too long for any.
    pub fn of(text: &str) -> Option<Qr> {
        use qrcodegen::{QrCode, QrCodeEcc};
        let code = QrCode::encode_text(text, QrCodeEcc::Low).ok()?;
        let size = code.size();
        let dark = (0..size)
            .flat_map(|y| (0..size).map(move |x| (x, y)))
            .map(|(x, y)| code.get_module(x, y))
            .collect();
        Some(Qr {
            size: size as u32,
            dark,
        })
    }

    pub fn at(&self, x: u32, y: u32) -> bool {
        self.dark
            .get((y * self.size + x) as usize)
            .copied()
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(title: &str, kind: Kind, unlocked: bool) -> Step {
        Step {
            id: title.bytes().map(u32::from).sum(),
            title: title.to_string(),
            description: format!("{title}, done"),
            points: 5,
            kind,
            unlocked,
        }
    }

    #[test]
    fn the_next_goal_is_the_first_story_step_still_locked_and_the_win_comes_last() {
        let set = [
            step("Win", Kind::Win, false),
            step("Badge 1", Kind::Progression, true),
            step("Shiny", Kind::Standard, false),
            step("Badge 2", Kind::Progression, false),
            step("Badge 3", Kind::Progression, false),
        ];
        let (goals, guessed, beaten) = next_goals(&set, &[]);
        let titles: Vec<_> = goals.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Badge 2", "Badge 3", "Win"]);
        assert!(!guessed && !beaten);
    }

    #[test]
    fn goals_marked_done_are_passed_over_as_unlocked_ones_are() {
        let set = [
            step("Badge 1", Kind::Progression, false),
            step("Badge 2", Kind::Progression, false),
            step("Badge 3", Kind::Progression, false),
            step("Win", Kind::Win, false),
        ];
        let marked = [set[0].id, set[1].id];
        let (goals, _, beaten) = next_goals(&set, &marked);
        let titles: Vec<_> = goals.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Badge 3", "Win"]);
        assert!(!beaten);
        let all: Vec<u32> = set.iter().map(|s| s.id).collect();
        assert!(
            next_goals(&set, &all).2,
            "every story goal marked is the story done"
        );
    }

    #[test]
    fn a_set_without_a_story_is_read_in_its_order_and_said_to_be_guessed() {
        let set = [
            step("First", Kind::Standard, true),
            step("Second", Kind::Missable, false),
            step("Third", Kind::Standard, false),
        ];
        let (goals, guessed, _) = next_goals(&set, &[]);
        assert_eq!(goals[0].title, "Second");
        assert!(guessed);
    }

    #[test]
    fn a_story_all_unlocked_is_beaten() {
        let set = [
            step("Win", Kind::Win, true),
            step("Extra", Kind::Standard, false),
        ];
        let (goals, guessed, beaten) = next_goals(&set, &[]);
        assert!(goals.is_empty() && !guessed && beaten);
    }

    #[test]
    fn the_question_names_the_game_the_place_and_the_goal() {
        let hint = Hint {
            game: "Pokemon Emerald".into(),
            system: "Game Boy Advance".into(),
            place: Some("Route 110, 4 badges".into()),
            goals: vec![Goal {
                id: 1,
                title: "Dynamo".into(),
                description: "Beat Wattson.".into(),
            }],
            ..Hint::default()
        };
        assert_eq!(
            hint.question(true),
            "I'm playing Pokemon Emerald on the Game Boy Advance. Right now: Route 110, 4 \
             badges. My next story goal is \"Dynamo\": Beat Wattson. A screenshot of my screen \
             is attached. Where should I go and what should I do next? Give a short hint, under \
             80 words, without spoiling the story."
        );
        assert!(!hint.question(false).contains("screenshot"));
    }

    #[test]
    fn a_chat_link_carries_the_question_percent_encoded() {
        assert_eq!(
            Chat::Claude.link("Where to? A&B"),
            "https://claude.ai/new?q=Where+to%3F+A%26B"
        );
        assert_eq!(Chat::of("perplexity"), Chat::Perplexity);
        assert_eq!(Chat::of("nonsense"), Chat::ChatGpt);
    }

    #[test]
    fn a_link_makes_a_qr_code_a_phone_can_read() {
        let hint = Hint {
            game: "Pokemon - Emerald Version".into(),
            system: "Game Boy Advance".into(),
            place: Some("Exploring Route 110 | 4 badges | Team: Blaziken Lv 38".into()),
            goals: vec![Goal {
                id: 1,
                title: "Dynamo Badge".into(),
                description: "Defeat Wattson at the Mauville City Gym".into(),
            }],
            ..Hint::default()
        };
        let qr = Qr::of(&Chat::ChatGpt.link(&hint.question(false))).expect("too long for a QR");
        // small enough to draw at two art pixels a module on the page, under the panel's title
        assert!(qr.size <= crate::hint::QR_MAX, "{} modules", qr.size);
        assert_eq!(qr.dark.len() as u32, qr.size * qr.size);
        // a finder pattern's dark corner
        assert!(qr.at(0, 0));
    }
}
