//! Game Hint in the in-game menu: what it says without RetroAchievements, Ask on Phone's QR
//! code, Ask AI with a stand-in for the service, and Settings › Gameplay › Game Hints, where the
//! service, its key and the phone's chat app are picked. Nothing here reaches the network.

use std::sync::{Arc, Mutex};

use omega_cheevos::{Kind, Step};
use omega_input::{Action, Btn};
use omega_store::{read_app_state, AppState};
use omega_zero::app::{App, Phase};
use omega_zero::hint_ai::{keyed, Ask, Provider};
use omega_zero::nav::Dir;
use omega_zero::options::{OptionRow, OptionsPage, OptionsScreen};
use omega_zero::pause_menu::{PausePage, PauseRow, MENU_REVEAL_MS};

use crate::common::{app_playing_as, tmp_root_with_carts};

fn press(a: &mut App, btn: Btn) {
    a.apply(Action::GbaDown(btn));
    a.apply(Action::GbaUp(btn));
    a.finish_slide();
}

fn open_menu(a: &mut App) {
    let now = a.now();
    a.apply(Action::QuickMenu);
    a.tick_ms(now + MENU_REVEAL_MS);
}

fn rows(a: &App) -> Vec<PauseRow> {
    a.pause_view()
        .map(|v| v.lines.iter().map(|l| l.row).collect())
        .unwrap_or_default()
}

fn page(a: &App) -> Option<PausePage> {
    a.pause_page()
}

/// The cursor down to `row` on the page up, and A on it.
fn choose(a: &mut App, row: PauseRow) {
    for _ in 0..12 {
        let view = a.pause_view().expect("the menu is not up");
        if view.lines[view.lit].row == row {
            return press(a, Btn::A);
        }
        press(a, Btn::Down);
    }
    panic!("no {row:?} in {:?}", rows(a));
}

/// Emerald in play, Game Hint's page open; `state` is the card's state but for the cart.
fn on_hint_page(state: AppState) -> (tempfile::TempDir, App) {
    let d = tmp_root_with_carts(&["Emerald"]);
    let mut a = app_playing_as(d.path(), state);
    open_menu(&mut a);
    choose(&mut a, PauseRow::Hint);
    assert_eq!(page(&a), Some(PausePage::Hint));
    (d, a)
}

#[test]
fn without_retroachievements_game_hint_says_why_and_still_offers_both_ways_to_ask() {
    let (_d, mut a) = on_hint_page(AppState::default());
    // no goals to name: Where You Are says why, the ways to ask stay
    assert_eq!(
        rows(&a),
        [PauseRow::HintWhere, PauseRow::HintPhone, PauseRow::HintAi]
    );
    let view = a.pause_view().unwrap();
    assert_eq!(view.title, "GAME HINT");
    assert_eq!(
        view.note,
        "Switch on RetroAchievements in Settings to see this"
    );
    let hint = a.hint().expect("nothing was read");
    assert_eq!(hint.game, "Emerald");
    assert_eq!(hint.system, "Game Boy Advance");
    assert!(!hint.found);
    assert_eq!(view.lines[1].label, "Ask on Phone");
    assert_eq!(view.lines[1].value.as_deref(), Some("CHATGPT"));
    // the phone is told only the game: the note points at Ask AI
    press(&mut a, Btn::Down);
    assert!(a.pause_view().unwrap().note.contains("Ask AI"));
}

#[test]
fn ask_ai_stands_faint_without_a_key_and_says_where_one_goes() {
    let (d, mut a) = on_hint_page(AppState::default());
    let line = |a: &App| {
        let view = a.pause_view().unwrap();
        view.lines
            .into_iter()
            .find(|l| l.row == PauseRow::HintAi)
            .unwrap()
    };
    assert!(line(&a).dim);
    assert_eq!(line(&a).value.as_deref(), Some("NONE"));
    choose(&mut a, PauseRow::HintAi);
    // refused: still on the page
    assert_eq!(page(&a), Some(PausePage::Hint));
    assert!(a
        .pause_view()
        .unwrap()
        .note
        .contains("Settings › Gameplay › Game Hints"));
    // Right picks Gemini, still with no key
    press(&mut a, Btn::Right);
    assert_eq!(line(&a).value.as_deref(), Some("GEMINI"));
    assert!(line(&a).dim);
    assert_eq!(
        a.pause_view().unwrap().note,
        "No Gemini API key: add one in Settings › Gameplay › Game Hints (free tier)"
    );
    assert_eq!(read_app_state(d.path()).hint_ai, "gemini");
    // a key for Claude, a step on: Ask AI stands as any row
    key_on_card(&d, Provider::Claude, "sk-ant-test");
    press(&mut a, Btn::Right);
    assert_eq!(line(&a).value.as_deref(), Some("CLAUDE"));
    assert!(!line(&a).dim);
    // Left from Gemini goes round to the last
    press(&mut a, Btn::Left);
    press(&mut a, Btn::Left);
    assert_eq!(line(&a).value.as_deref(), Some("OPENROUTER"));
}

#[test]
fn left_and_right_on_ask_on_phone_pick_the_chat_app() {
    let (d, mut a) = on_hint_page(AppState::default());
    while a.pause_view().map(|v| v.lines[v.lit].row) != Some(PauseRow::HintPhone) {
        press(&mut a, Btn::Down);
    }
    press(&mut a, Btn::Right);
    let view = a.pause_view().unwrap();
    assert_eq!(view.lines[view.lit].value.as_deref(), Some("CLAUDE"));
    assert_eq!(read_app_state(d.path()).hint_phone, "claude");
    assert!(a.phone_link().unwrap().starts_with("https://claude.ai/"));
    press(&mut a, Btn::Left);
    press(&mut a, Btn::Left);
    assert_eq!(read_app_state(d.path()).hint_phone, "copilot");
}

fn story_step(id: u32, title: &str, kind: Kind) -> Step {
    Step {
        id,
        title: title.to_string(),
        description: format!("Beat {title}."),
        points: 10,
        kind,
        unlocked: false,
    }
}

/// Emerald with a set of three badges and the win, as if RetroAchievements loaded it.
fn with_badges(d: &tempfile::TempDir) -> App {
    let mut a = app_playing_as(d.path(), AppState::default());
    a.use_hint_story(
        "Pokemon Emerald",
        vec![
            story_step(11, "Roxanne", Kind::Progression),
            story_step(12, "Brawly", Kind::Progression),
            story_step(13, "Wattson", Kind::Progression),
            story_step(99, "Champion", Kind::Win),
        ],
    );
    open_menu(&mut a);
    choose(&mut a, PauseRow::Hint);
    a
}

fn marks(d: &tempfile::TempDir) -> String {
    std::fs::read_to_string(d.path().join("Config/hint_done.ini")).unwrap_or_default()
}

#[test]
fn a_goal_marked_done_names_the_next_and_is_kept_for_the_game() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let mut a = with_badges(&d);
    assert_eq!(
        rows(&a),
        [
            PauseRow::HintWhere,
            PauseRow::HintGoal,
            PauseRow::HintLater,
            PauseRow::HintPhone,
            PauseRow::HintAi
        ]
    );
    let goal = |a: &App| a.hint().unwrap().goals[0].title.clone();
    assert_eq!(goal(&a), "Roxanne");
    press(&mut a, Btn::Down);
    assert_eq!(
        a.pause_view().unwrap().note,
        "Roxanne: Beat Roxanne. Done already? A marks it."
    );
    // two marked done: Wattson is next, and the question says so
    press(&mut a, Btn::A);
    press(&mut a, Btn::A);
    assert_eq!(goal(&a), "Wattson");
    assert!(a
        .pause_view()
        .unwrap()
        .note
        .ends_with("Y takes the last mark back."));
    assert!(a.phone_link().unwrap().contains("Wattson"));
    // Y takes Brawly back
    press(&mut a, Btn::Y);
    assert_eq!(goal(&a), "Brawly");
    assert_eq!(marks(&d).trim(), "gba/Emerald = 11");
    // kept on the card: the menu opened again still starts past Roxanne
    a.apply(Action::QuickMenu);
    let mut a = with_badges(&d);
    assert_eq!(goal(&a), "Brawly");
    // every goal marked: the story is done, and only Y does anything
    press(&mut a, Btn::Down);
    for _ in 0..3 {
        press(&mut a, Btn::A);
    }
    assert!(a.hint().unwrap().beaten);
    assert!(a
        .pause_view()
        .unwrap()
        .note
        .starts_with("Every story goal is done"));
    for _ in 0..4 {
        press(&mut a, Btn::Y);
    }
    assert_eq!(goal(&a), "Roxanne");
    assert_eq!(marks(&d).trim(), "");
}

#[test]
fn ask_on_phone_shows_a_qr_code_of_the_chat_with_the_question_in_it() {
    let (_d, mut a) = on_hint_page(AppState {
        hint_phone: "claude".into(),
        ..AppState::default()
    });
    let link = a.phone_link().unwrap();
    assert!(
        link.starts_with("https://claude.ai/new?q=I%27m+playing+Emerald+on+the+Game+Boy+Advance."),
        "{link}"
    );
    choose(&mut a, PauseRow::HintPhone);
    assert_eq!(page(&a), Some(PausePage::HintPhone));
    let view = a.pause_view().unwrap();
    let qr = view.qr.expect("no QR code");
    assert!(qr.size >= 21 && qr.size <= omega_zero::hint::QR_MAX);
    assert!(view.note.contains("Claude"), "{}", view.note);
    // B goes back to the page, on Ask on Phone
    press(&mut a, Btn::B);
    assert_eq!(page(&a), Some(PausePage::Hint));
    assert_eq!(
        a.pause_view().map(|v| v.lines[v.lit].row),
        Some(PauseRow::HintPhone)
    );
}

/// The card's key for `provider`, written as a computer would.
fn key_on_card(d: &tempfile::TempDir, provider: Provider, key: &str) {
    omega_zero::hint_ai::keep(d.path(), provider, "key", key).unwrap();
}

#[test]
fn ask_ai_sends_the_question_with_the_key_and_shows_the_answer() {
    let d = tmp_root_with_carts(&["Emerald"]);
    key_on_card(&d, Provider::Gemini, "AIza-test");
    let mut a = app_playing_as(
        d.path(),
        AppState {
            hint_ai: "gemini".into(),
            ..AppState::default()
        },
    );
    let asked: Arc<Mutex<Vec<Ask>>> = Arc::default();
    let seen = asked.clone();
    let answer = (1..=40)
        .map(|i| format!("Step {i} of the way."))
        .collect::<Vec<_>>()
        .join(" ");
    a.use_hint_asker(move |ask| {
        seen.lock().unwrap().push(ask.clone());
        Ok(answer.clone())
    });
    open_menu(&mut a);
    choose(&mut a, PauseRow::Hint);
    assert_eq!(rows(&a).last(), Some(&PauseRow::HintAi));
    choose(&mut a, PauseRow::HintAi);
    assert_eq!(page(&a), Some(PausePage::HintAnswer));
    let start = std::time::Instant::now();
    while a.hint_answer_text().starts_with("Asking") {
        assert!(start.elapsed().as_secs() < 5, "no answer came");
        let now = a.now();
        a.tick_ms(now + 16);
    }
    let ask = asked.lock().unwrap()[0].clone();
    assert_eq!(ask.provider, Provider::Gemini);
    assert_eq!(ask.key, "AIza-test");
    assert!(ask.question.contains("Emerald"), "{}", ask.question);
    let view = a.pause_view().unwrap();
    let shown = view.answer.expect("no answer shown");
    assert_eq!(shown.len(), omega_zero::hint_menu::ANSWER_LINES);
    assert!(shown[0].starts_with("Step 1 "), "{shown:?}");
    // the answer is longer than the panel: Down scrolls it, Up back
    press(&mut a, Btn::Down);
    assert_ne!(a.pause_view().unwrap().answer.unwrap()[0], shown[0]);
    press(&mut a, Btn::Up);
    assert_eq!(a.pause_view().unwrap().answer.unwrap()[0], shown[0]);
    // shown again on coming back, not asked anew
    press(&mut a, Btn::B);
    choose(&mut a, PauseRow::HintAi);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn a_refused_question_says_why() {
    let d = tmp_root_with_carts(&["Emerald"]);
    key_on_card(&d, Provider::Claude, "sk-ant-test");
    let mut a = app_playing_as(
        d.path(),
        AppState {
            hint_ai: "claude".into(),
            ..AppState::default()
        },
    );
    a.use_hint_asker(|_| Err("invalid x-api-key".to_string()));
    open_menu(&mut a);
    choose(&mut a, PauseRow::Hint);
    choose(&mut a, PauseRow::HintAi);
    let start = std::time::Instant::now();
    while a.hint_answer_text().starts_with("Asking") {
        assert!(start.elapsed().as_secs() < 5, "no answer came");
        let now = a.now();
        a.tick_ms(now + 16);
    }
    assert_eq!(
        a.hint_answer_text(),
        "Claude could not answer: invalid x-api-key"
    );
}

/// Settings › Gameplay › Game Hints, open.
fn on_hints_settings() -> (tempfile::TempDir, App) {
    let d = tmp_root_with_carts(&["Emerald"]);
    let mut a = crate::common::boot(d.path());
    a.go(
        Phase::Options(OptionsScreen::new(OptionsPage::Gameplay)),
        Dir::Deeper,
    );
    a.finish_slide();
    while !matches!(a.phase(), Phase::Options(s) if s.row == OptionRow::GameHints) {
        press(&mut a, Btn::Down);
    }
    press(&mut a, Btn::A);
    assert!(matches!(a.phase(), Phase::Options(s) if s.page == OptionsPage::Hints));
    (d, a)
}

fn to_row(a: &mut App, row: OptionRow) {
    while !matches!(a.phase(), Phase::Options(s) if s.row == row) {
        press(a, Btn::Down);
    }
}

#[test]
fn game_hints_picks_the_ai_and_keeps_its_key_typed_on_the_keyboard() {
    let (d, mut a) = on_hints_settings();
    assert_eq!(a.option_text(OptionRow::HintAi), "OFF");
    assert_eq!(a.option_text(OptionRow::HintFree), "GEMINI");
    // the free tier's row picks Gemini
    to_row(&mut a, OptionRow::HintFree);
    press(&mut a, Btn::A);
    assert_eq!(a.option_text(OptionRow::HintAi), "GEMINI");
    assert_eq!(read_app_state(d.path()).hint_ai, "gemini");
    assert_eq!(a.option_text(OptionRow::HintKey), "NONE");
    assert_eq!(a.option_text(OptionRow::HintModel), "gemini-flash-latest");
    // A on API Key: the keyboard, which takes a key longer than a passphrase
    to_row(&mut a, OptionRow::HintKey);
    let note = a.options_view().unwrap().note;
    assert!(note.contains("aistudio.google.com"), "{note}");
    press(&mut a, Btn::A);
    let typing = a.typing().expect("no keyboard");
    assert_eq!(typing.prompt, "Your Gemini API key");
    for _ in 0..100 {
        press(&mut a, Btn::A);
    }
    assert_eq!(a.typing().unwrap().keys.text.len(), 100);
    press(&mut a, Btn::Start);
    assert!(a.typing().is_none());
    assert_eq!(keyed(d.path(), Provider::Gemini).key.len(), 100);
    assert_eq!(a.option_text(OptionRow::HintKey), "SET");
    // Y clears it
    press(&mut a, Btn::Y);
    assert_eq!(a.option_text(OptionRow::HintKey), "NONE");
    // Left from Gemini goes back to off, Right on through the services
    to_row(&mut a, OptionRow::HintAi);
    press(&mut a, Btn::Left);
    assert_eq!(a.option_text(OptionRow::HintAi), "OFF");
    press(&mut a, Btn::Left);
    assert_eq!(a.option_text(OptionRow::HintAi), "OPENROUTER");
}

#[test]
fn the_phone_chat_steps_through_the_apps_and_is_kept() {
    let (d, mut a) = on_hints_settings();
    to_row(&mut a, OptionRow::HintPhone);
    assert_eq!(a.option_text(OptionRow::HintPhone), "CHATGPT");
    press(&mut a, Btn::Right);
    assert_eq!(a.option_text(OptionRow::HintPhone), "CLAUDE");
    press(&mut a, Btn::Right);
    assert_eq!(a.option_text(OptionRow::HintPhone), "GOOGLE AI");
    assert_eq!(read_app_state(d.path()).hint_phone, "google");
}

#[test]
fn friends_settings_say_start_and_menu_open_the_list() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let mut a = crate::common::boot(d.path());
    a.go(
        Phase::Options(OptionsScreen::new(OptionsPage::Friends)),
        Dir::Deeper,
    );
    a.finish_slide();
    to_row(&mut a, OptionRow::FriendsOpen);
    assert_eq!(a.option_text(OptionRow::FriendsOpen), "START+MENU");
    let note = a.options_view().unwrap().note;
    assert!(note.contains("START+MENU"), "{note}");
    press(&mut a, Btn::A);
    assert!(a.friends_view().is_some(), "A opened no friends list");
}

/// `face` as a PNG in `SCRATCH_PNG_DIR`, where that is set, to look at.
fn keep_png(face: &omega_ui::UndoFace, name: &str) {
    let Ok(dir) = std::env::var("SCRATCH_PNG_DIR") else {
        return;
    };
    let path = format!(
        "{dir}/hint-{name}-{}x{}.png",
        omega_gfx::out_w(),
        omega_gfx::out_h()
    );
    let file = std::fs::File::create(&path).expect("create png");
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), face.w, face.h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .expect("png header")
        .write_image_data(&face.rgba)
        .expect("png data");
}

#[test]
fn every_hint_page_fits_the_screen_the_qr_code_whole() {
    use omega_zero::pause_menu::pause_panel_face;
    let (_d, mut a) = on_hint_page(AppState::default());
    let pal = omega_ui::kit::palette::palette(0);
    let [_, page_h] = omega_ui::kit::layout::page();
    let face = pause_panel_face(&a.pause_view().unwrap(), pal);
    keep_png(&face, "page");
    assert!(face.h <= page_h, "GAME HINT is {} tall of {page_h}", face.h);
    choose(&mut a, PauseRow::HintPhone);
    let view = a.pause_view().unwrap();
    let qr = view.qr.clone().unwrap();
    let face = pause_panel_face(&view, pal);
    keep_png(&face, "phone");
    assert!(
        face.h <= page_h,
        "ASK ON PHONE is {} tall of {page_h}",
        face.h
    );
    // the largest code a link may make fits too
    let biggest = omega_zero::hint::Qr {
        size: omega_zero::hint::QR_MAX,
        dark: vec![true; (omega_zero::hint::QR_MAX * omega_zero::hint::QR_MAX) as usize],
    };
    let face = pause_panel_face(
        &omega_zero::pause_menu::PauseView {
            qr: Some(biggest),
            ..view
        },
        pal,
    );
    assert!(
        face.h <= page_h,
        "a {}-module code is {} tall of {page_h}",
        omega_zero::hint::QR_MAX,
        face.h
    );
    assert!(qr.size <= omega_zero::hint::QR_MAX);
    // a game with goals: its rows and a goal's note, the phone's row lit with its arrows
    let d = tmp_root_with_carts(&["Emerald"]);
    let mut a = with_badges(&d);
    press(&mut a, Btn::Down);
    let face = pause_panel_face(&a.pause_view().unwrap(), pal);
    keep_png(&face, "goal");
    assert!(
        face.h <= page_h,
        "GAME HINT with goals is {} tall of {page_h}",
        face.h
    );
    for _ in 0..2 {
        press(&mut a, Btn::Down);
    }
    let face = pause_panel_face(&a.pause_view().unwrap(), pal);
    keep_png(&face, "goal-phone");
}
