//! Shared in-window modal focus host (WCAG 2.2 SC 2.1.2 & SC 2.4.3).
//!
//! Coordinates modal scrim rendering, initial keyboard focus placement on a safe
//! or primary control, background-panel gating, and focus restoration when the
//! modal closes (via button, titlebar X, or Escape).

use egui::{Id, Order, Vec2};

use super::{dialog_screen_limit, modal_scrim};
use crate::theme::ThemePalette;

#[derive(Debug, Clone)]
struct ModalEntry {
    id: Id,
    saved_focus: Option<Id>,
    initial_focus_applied: bool,
}

/// Tracks the stack of open in-window modals so each modal saves the previously
/// focused widget ID on open, applies one-shot initial focus inside the dialog,
/// and restores saved focus when closed.
#[derive(Debug, Default)]
pub struct ModalFocusHost {
    stack: Vec<ModalEntry>,
    last_background_focus: Option<Id>,
}

impl ModalFocusHost {
    /// Captures the currently focused background widget before panels are rendered
    /// disabled on the frame a modal opens (disabling a panel causes egui to clear
    /// focus on the disabled widget before the modal window is rendered).
    pub fn record_background_focus(&mut self, ctx: &egui::Context) {
        if self.stack.is_empty() {
            if let Some(focused) = ctx.memory(|m| m.focused()) {
                self.last_background_focus = Some(focused);
            }
        }
    }
    /// Synchronizes the modal focus stack with the ordered list of currently open
    /// in-window modal IDs (bottom-most first, top-most last).
    ///
    /// Any modal that closed since the previous frame is popped and its saved
    /// focus is restored (for the top-most closed modal). Any newly opened modal
    /// captures the currently focused `egui::Id` so it can be restored on close.
    pub fn sync_open_modals(&mut self, ctx: &egui::Context, open_ids: &[Id]) {
        // Pop closed modals from the top of the stack, restoring the saved focus
        // of the first closed modal that had a saved focus target.
        let mut restore_target: Option<Id> = None;
        self.stack.retain(|entry| {
            let still_open = open_ids.contains(&entry.id);
            if !still_open && entry.saved_focus.is_some() {
                restore_target = entry.saved_focus;
            }
            still_open
        });

        // Push any newly opened modals in order, saving current focus.
        let mut pushed_new = false;
        for &id in open_ids {
            if !self.stack.iter().any(|e| e.id == id) {
                let saved_focus = ctx.memory(|m| m.focused()).or_else(|| {
                    self.stack
                        .is_empty()
                        .then_some(self.last_background_focus)
                        .flatten()
                });
                self.stack.push(ModalEntry {
                    id,
                    saved_focus,
                    initial_focus_applied: false,
                });
                pushed_new = true;
            }
        }

        // Only restore focus when no new modal just opened on the same frame.
        if !pushed_new {
            if let Some(prev_id) = restore_target {
                ctx.memory_mut(|m| m.request_focus(prev_id));
                ctx.request_repaint();
            }
        }
    }

    /// Returns `true` if `modal_id` still needs its one-shot initial focus applied.
    pub fn needs_initial_focus(&self, modal_id: Id) -> bool {
        self.stack
            .iter()
            .find(|e| e.id == modal_id)
            .is_some_and(|e| !e.initial_focus_applied)
    }

    /// Marks `modal_id` as having applied initial focus and requests focus on `target`.
    pub fn apply_initial_focus(&mut self, ctx: &egui::Context, modal_id: Id, target: Id) {
        if let Some(entry) = self.stack.iter_mut().find(|e| e.id == modal_id) {
            if !entry.initial_focus_applied {
                ctx.memory_mut(|m| m.request_focus(target));
                entry.initial_focus_applied = true;
            }
        }
    }

    /// Ensures `modal_id` is registered on the stack (capturing current focus if new).
    pub fn ensure_entered(&mut self, ctx: &egui::Context, modal_id: Id) {
        if !self.stack.iter().any(|e| e.id == modal_id) {
            let saved_focus = ctx.memory(|m| m.focused()).or_else(|| {
                self.stack
                    .is_empty()
                    .then_some(self.last_background_focus)
                    .flatten()
            });
            self.stack.push(ModalEntry {
                id: modal_id,
                saved_focus,
                initial_focus_applied: false,
            });
        }
    }

    #[cfg(test)]
    pub fn active_modal_ids(&self) -> Vec<Id> {
        self.stack.iter().map(|e| e.id).collect()
    }
}

/// Configuration for [`show_modal_window`].
pub struct ModalWindowConfig<'a> {
    pub id: Id,
    pub title: &'a str,
    pub default_width: f32,
    pub default_height: Option<f32>,
    pub resizable: bool,
    pub order: Order,
    pub render_scrim: bool,
    pub interactive: bool,
}

/// Handle passed to modal body closures so a dialog can nominate its preferred
/// initial keyboard focus target (e.g., Cancel in `DeleteConfirm`).
pub struct ModalFocusHandle {
    needs_initial_focus: bool,
    chosen_target: Option<Id>,
}

impl ModalFocusHandle {
    /// Nominates `id` as the initial focus control when the modal first opens.
    /// Subsequent calls are ignored if a target was already nominated.
    pub fn set_initial_focus(&mut self, id: Id) {
        if self.needs_initial_focus && self.chosen_target.is_none() {
            self.chosen_target = Some(id);
        }
    }

    /// Convenience helper accepting an `egui::Response`.
    pub fn set_initial_focus_response(&mut self, resp: &egui::Response) {
        self.set_initial_focus(resp.id);
    }
}

/// Renders an in-window modal using the shared scrim, centered viewport-clamped
/// window geometry, and [`ModalFocusHost`] focus lifecycle.
pub fn show_modal_window(
    ctx: &egui::Context,
    focus_host: &mut ModalFocusHost,
    cfg: ModalWindowConfig<'_>,
    keep_open: &mut bool,
    p: ThemePalette,
    add_contents: impl FnOnce(&mut egui::Ui, &mut ModalFocusHandle),
) {
    focus_host.ensure_entered(ctx, cfg.id);
    let mut handle = ModalFocusHandle {
        needs_initial_focus: cfg.interactive && focus_host.needs_initial_focus(cfg.id),
        chosen_target: None,
    };

    let limit = dialog_screen_limit(ctx);
    if cfg.render_scrim {
        modal_scrim(ctx, p);
    }

    let mut win = egui::Window::new(cfg.title)
        .id(cfg.id)
        .order(cfg.order)
        .open(keep_open)
        .collapsible(false)
        .resizable(cfg.resizable)
        .default_width(cfg.default_width.min(limit.x))
        .max_width(limit.x)
        .max_height(limit.y)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO);
    if let Some(h) = cfg.default_height {
        win = win.default_height(h.min(limit.y));
    }

    win.show(ctx, |ui| {
        if !cfg.interactive {
            ui.disable();
        }
        add_contents(ui, &mut handle);
    });

    if let Some(target) = handle.chosen_target {
        focus_host.apply_initial_focus(ctx, cfg.id, target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{apply_theme, AppThemeKind};

    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn modal_focus_host_saves_moves_and_restores_focus_and_traps_tab() {
        let ctx = egui::Context::default();
        let p = apply_theme(&ctx, AppThemeKind::Dark);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut host = ModalFocusHost::default();
        let modal_id = Id::new("test_delete_confirm");

        let mut trigger_btn_id = Id::NULL;
        let mut bg_btn_id = Id::NULL;
        let mut cancel_btn_id = Id::NULL;
        let mut delete_btn_id = Id::NULL;

        let run_frame = |host: &mut ModalFocusHost,
                         modal_open: bool,
                         focus_trigger: bool,
                         events: Vec<egui::Event>,
                         trigger_btn_id: &mut Id,
                         bg_btn_id: &mut Id,
                         cancel_btn_id: &mut Id,
                         delete_btn_id: &mut Id| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                host.record_background_focus(ctx);
                egui::TopBottomPanel::top("bg_toolbar").show(ctx, |ui| {
                    if modal_open {
                        ui.disable();
                    }
                    let t = ui.button("Delete");
                    *trigger_btn_id = t.id;
                    if focus_trigger {
                        t.request_focus();
                    }
                    let b = ui.button("Settings");
                    *bg_btn_id = b.id;
                });

                let mut keep_open = true;
                if modal_open {
                    show_modal_window(
                        ctx,
                        host,
                        ModalWindowConfig {
                            id: modal_id,
                            title: "Confirm Delete",
                            default_width: 360.0,
                            default_height: None,
                            resizable: false,
                            order: Order::Middle,
                            render_scrim: true,
                            interactive: true,
                        },
                        &mut keep_open,
                        p,
                        |ui, focus| {
                            let cancel = ui.button("Cancel");
                            *cancel_btn_id = cancel.id;
                            focus.set_initial_focus_response(&cancel);
                            let del = ui.button("Confirm Delete");
                            *delete_btn_id = del.id;
                        },
                    );
                }

                let open_ids: Vec<Id> = if modal_open { vec![modal_id] } else { vec![] };
                host.sync_open_modals(ctx, &open_ids);
            });
        };

        // Frame 1-2: focus the background trigger button before opening modal.
        run_frame(
            &mut host,
            false,
            true,
            vec![],
            &mut trigger_btn_id,
            &mut bg_btn_id,
            &mut cancel_btn_id,
            &mut delete_btn_id,
        );
        run_frame(
            &mut host,
            false,
            false,
            vec![],
            &mut trigger_btn_id,
            &mut bg_btn_id,
            &mut cancel_btn_id,
            &mut delete_btn_id,
        );
        assert_eq!(ctx.memory(|m| m.focused()), Some(trigger_btn_id));

        // Frame 3-4: open modal -> initial focus moves to safe Cancel button.
        run_frame(
            &mut host,
            true,
            false,
            vec![],
            &mut trigger_btn_id,
            &mut bg_btn_id,
            &mut cancel_btn_id,
            &mut delete_btn_id,
        );
        run_frame(
            &mut host,
            true,
            false,
            vec![],
            &mut trigger_btn_id,
            &mut bg_btn_id,
            &mut cancel_btn_id,
            &mut delete_btn_id,
        );
        assert_eq!(host.active_modal_ids(), vec![modal_id]);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(cancel_btn_id),
            "DeleteConfirm must place initial focus on Cancel, not Delete"
        );

        // Press Tab / Shift+Tab repeatedly while modal is open: focus must NEVER hit background widgets.
        for mods in [
            egui::Modifiers::NONE,
            egui::Modifiers::NONE,
            egui::Modifiers::NONE,
            egui::Modifiers::SHIFT,
            egui::Modifiers::SHIFT,
        ] {
            run_frame(
                &mut host,
                true,
                false,
                vec![key_event(egui::Key::Tab, mods)],
                &mut trigger_btn_id,
                &mut bg_btn_id,
                &mut cancel_btn_id,
                &mut delete_btn_id,
            );
            let focused = ctx.memory(|m| m.focused());
            assert_ne!(
                focused,
                Some(trigger_btn_id),
                "Tab must not escape to disabled background trigger"
            );
            assert_ne!(
                focused,
                Some(bg_btn_id),
                "Tab must not escape to disabled background toolbar"
            );
        }

        // Close modal -> focus restores to trigger_btn_id.
        run_frame(
            &mut host,
            false,
            false,
            vec![],
            &mut trigger_btn_id,
            &mut bg_btn_id,
            &mut cancel_btn_id,
            &mut delete_btn_id,
        );
        run_frame(
            &mut host,
            false,
            false,
            vec![],
            &mut trigger_btn_id,
            &mut bg_btn_id,
            &mut cancel_btn_id,
            &mut delete_btn_id,
        );
        assert!(host.active_modal_ids().is_empty());
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(trigger_btn_id),
            "Closing modal must restore focus to the control that opened it"
        );
    }
}
