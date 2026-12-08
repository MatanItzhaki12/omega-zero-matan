//! The on-screen keyboard, which the Network screen raises for a passphrase and the Labels
//! and Settings > Gameplay screens for an account: a modal over the backdrop, titled with what
//! it asks for.

use omega_input::{Action, Btn};
use omega_ui::{Draw, Keyboard, KeyboardFaces, KeyboardScreen};

use crate::app::{App, Phase};
use crate::list_view::TypingView;
use crate::wifi::shown;

impl App {
    /// The keyboard in use, and what it is asking for.
    pub fn typing(&self) -> Option<TypingView<'_>> {
        self.friends_typing()
            .or_else(|| typing_of(&self.phase))
            .or_else(|| self.link_typing_view())
    }

    /// The keyboard's faces as the sync last baked them. They stay once the keyboard is put
    /// away, so it can still be drawn sliding out.
    pub fn set_keyboard_faces(&mut self, faces: KeyboardFaces) {
        self.keyboard_faces = Some(faces);
    }

    pub fn keyboard_faces(&self) -> Option<&KeyboardFaces> {
        self.keyboard_faces.as_ref()
    }

    pub(crate) fn draw_keyboard(&self, t: &TypingView, out: &mut Vec<Draw>) {
        KeyboardScreen {
            keys: t.keys,
            faces: self.keyboard_faces.as_ref(),
        }
        .draw(out);
    }
}

/// The keyboard `phase` has up, and what it is asking for.
pub(crate) fn typing_of(phase: &Phase) -> Option<TypingView<'_>> {
    match phase {
        Phase::Network(screen) => screen.typing.as_ref().map(|t| TypingView {
            prompt: if t.refused {
                "A passphrase has 8 to 63 characters".to_string()
            } else {
                format!("Passphrase for {}", shown(&t.ssid))
            },
            keys: &t.keys,
            refused: t.refused,
        }),
        Phase::Labels(screen) => screen.typing.as_ref().map(|t| TypingView {
            prompt: t.prompt(),
            keys: &t.keys,
            refused: false,
        }),
        Phase::Options(screen) => screen.typing.as_ref().map(|t| TypingView {
            prompt: t.prompt(),
            keys: &t.keys,
            refused: false,
        }),
        _ => None,
    }
}

/// What a press did on the keyboard.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    /// It moved, typed or deleted.
    Edited,
    /// What is typed is given: A on the enter key, or START.
    Submit,
    /// The keyboard is put away: B on an empty field, or MENU.
    Cancel,
    /// Nothing the keyboard takes.
    Ignored,
}

/// A press on the on-screen keyboard, as every screen that raises it has the buttons: the D-pad
/// moves, A presses the key under it, B deletes (on an empty field it puts the keyboard away), X
/// shifts, Y types a space, L1 and R1 switch to the symbols, START gives what is typed, and MENU
/// puts the keyboard away.
pub(crate) fn type_key(keys: &mut Keyboard, action: Action) -> Typed {
    match action {
        Action::GbaDown(Btn::Up) => keys.up(),
        Action::GbaDown(Btn::Down) => keys.down(),
        Action::GbaDown(Btn::Left) => keys.left(),
        Action::GbaDown(Btn::Right) => keys.right(),
        Action::GbaDown(Btn::A) if keys.press() => return Typed::Submit,
        Action::GbaDown(Btn::A) => {}
        Action::GbaDown(Btn::B) if keys.text.is_empty() => return Typed::Cancel,
        Action::GbaDown(Btn::B) => keys.delete(),
        Action::GbaDown(Btn::X) => keys.shift(),
        Action::GbaDown(Btn::Y) => keys.type_char(' '),
        Action::GbaDown(Btn::L1 | Btn::R1) => keys.symbols(),
        Action::GbaDown(Btn::Start) => return Typed::Submit,
        Action::QuickMenu | Action::GameMenu => return Typed::Cancel,
        _ => return Typed::Ignored,
    }
    Typed::Edited
}
