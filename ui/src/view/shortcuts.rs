use super::*;

impl SessionView {
    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let wants_text = ctx.wants_keyboard_input();
        let roll_open = self.roll.open;
        let (save_as, save, open, new, copy, paste, cut, dup, del, undo_k, redo_k) =
            ctx.input_mut(|i| {
                let sa = i.consume_shortcut(&KeyboardShortcut::new(
                    Modifiers::COMMAND | Modifiers::SHIFT,
                    Key::S,
                ));
                let s = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S));
                let o = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::O));
                let n = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::N));
                let undo_k = !wants_text
                    && i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Z));
                let redo_k = !wants_text
                    && (i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Y))
                        || i.consume_shortcut(&KeyboardShortcut::new(
                            Modifiers::COMMAND | Modifiers::SHIFT,
                            Key::Z,
                        )));
                let clip_shortcuts = !wants_text && !roll_open;
                let copy = clip_shortcuts
                    && i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::C));
                let paste = clip_shortcuts
                    && i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::V));
                let cut = clip_shortcuts
                    && i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::X));
                let dup = clip_shortcuts
                    && i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::D));
                let del =
                    clip_shortcuts && (i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace));
                (sa, s, o, n, copy, paste, cut, dup, del, undo_k, redo_k)
            });
        if new {
            self.request_action(shared, PendingAction::New);
        }
        if open {
            self.request_action(shared, PendingAction::Open);
        }
        if save_as {
            self.spawn_file_dialog(DialogKind::Save);
        } else if save {
            self.project_save_or_ask(shared);
        }
        if undo_k {
            self.undo(shared);
        }
        if redo_k {
            self.redo(shared);
        }

        if copy {
            self.copy_selected_clip(shared);
        }
        if cut {
            self.cut_selected_clip(shared);
        }
        if paste {
            self.paste_clip(shared);
        }
        if dup {
            self.duplicate_selected_clip(shared);
        }
        if del {
            self.delete_selected_clip(shared);
        }
        if copy || cut || paste || dup || del {
            ctx.request_repaint();
        }

        let title = format!(
            "{}{} — Lanzadera",
            self.project_name(),
            if self.dirty { " *" } else { "" }
        );
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }
}
