//! The friends list's faces, each baked while it is up and again when what it shows or the
//! palette changes: the list or a friend's panel, in the options panels' look; the question
//! asking whether to remove a friend; and the toast in the corner when a friend comes online
//! or starts a game.

use omega_gfx::Compositor;
use omega_ui::kit::toast::note_face;

use crate::app::App;
use crate::frontend::lone::Baked;
use crate::options::{options_panel_face, OptionsView};
use crate::screens::question::question_face;

/// The friends list's textures.
#[derive(Default)]
pub(crate) struct FriendsTex {
    panel: Baked<(OptionsView, u8)>,
    question: Baked<(String, u8)>,
    note: Baked<(String, u8)>,
}

pub(crate) fn sync_friends(app: &mut App, compositor: &mut Compositor, tex: &mut FriendsTex) {
    let (colour, pal) = (app.palette_colour(), app.palette());
    if let Some(view) = app.friends_view() {
        if let Some(panel) = tex.panel.bake(compositor, (view, colour), |(view, _)| {
            options_panel_face(view, pal)
        }) {
            app.set_friends_panel(panel);
        }
    }
    if let Some(question) = app.friends_question() {
        if let Some(panel) = tex.question.bake(compositor, (question, colour), |(q, _)| {
            question_face("FRIENDS", q, pal)
        }) {
            app.set_friends_question(panel);
        }
    }
    if let Some(text) = app.friend_note_text().map(str::to_string) {
        if let Some(face) = tex
            .note
            .bake(compositor, (text, colour), |(text, _)| note_face(text, pal))
        {
            app.set_friend_note_face(face);
        }
    }
}
