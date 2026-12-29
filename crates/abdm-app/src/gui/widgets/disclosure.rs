//! Focus- and hover-accessible detail disclosures (WCAG 2.2 SC 1.4.13).
//!
//! Displays full text when a widget receives either keyboard focus or pointer
//! hover, keeps the popup visible while the trigger or popup itself is hovered
//! or focused, and dismisses on `Escape` without moving keyboard focus.

use egui::{Color32, CornerRadius, Id, Order, Pos2, Rect, RichText, Stroke};

use crate::theme::{ThemePalette, CONTAINER_CORNER_RADIUS};

const DISCLOSURE_STATE_KEY: &str = "abdm_focus_hover_disclosure_state";

#[derive(Debug, Clone, Default)]
struct DisclosureState {
    /// Disclosure trigger ID that was shown during the current or previous frame.
    active_id: Option<Id>,
    /// Whether the active disclosure was opened via keyboard focus (so Escape restores focus).
    active_was_focused: bool,
    /// Disclosure trigger ID dismissed via `Escape`; stays hidden until unfocused & unhovered.
    dismissed_id: Option<Id>,
    /// Disclosure trigger ID whose popup area was hovered last frame (hoverable SC 1.4.13).
    popup_hovered_id: Option<Id>,
}

fn state_id() -> Id {
    Id::new(DISCLOSURE_STATE_KEY)
}

/// Resets per-frame active tracking at the start of a frame before widgets render.
/// Call `dismiss_active_disclosure_on_escape` before this if handling Escape globally.
pub fn dismiss_active_disclosure_on_escape(ctx: &egui::Context) -> bool {
    let active = ctx.data(|d| {
        d.get_temp::<DisclosureState>(state_id())
            .and_then(|s| s.active_id.map(|id| (id, s.active_was_focused)))
    });
    let Some((active_id, was_focused)) = active else {
        return false;
    };
    let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if !esc {
        return false;
    }
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<DisclosureState>(state_id());
        st.active_id = None;
        st.active_was_focused = false;
        st.dismissed_id = Some(active_id);
        st.popup_hovered_id = None;
    });
    if was_focused {
        // egui clears focused widget on Escape during begin_pass; restore focus
        // to the trigger so dismissing the disclosure never moves keyboard focus.
        ctx.memory_mut(|m| m.request_focus(active_id));
    }
    ctx.request_repaint();
    true
}

/// Returns whether a focus/hover disclosure popup is currently open for `trigger_id`.
#[cfg(test)]
pub fn is_disclosure_active(ctx: &egui::Context, trigger_id: Id) -> bool {
    ctx.data(|d| {
        d.get_temp::<DisclosureState>(state_id())
            .is_some_and(|s| s.active_id == Some(trigger_id))
    })
}

/// Computes a screen-clamped popup origin just below `anchor`, flipping above if
/// the anchor is close to the bottom edge of `screen`.
fn disclosure_origin(anchor: Rect, screen: Rect) -> Pos2 {
    let gap = 4.0;
    let y = if anchor.bottom() + 90.0 > screen.bottom() && anchor.top() - 48.0 > screen.top() {
        (anchor.top() - 36.0).max(screen.top() + 4.0)
    } else {
        (anchor.bottom() + gap).min(screen.bottom() - 28.0)
    };
    let x = anchor.left().clamp(
        screen.left() + 4.0,
        (screen.right() - 120.0).max(screen.left() + 4.0),
    );
    Pos2::new(x, y)
}

/// Shows a persistent, hoverable, Escape-dismissible disclosure popup containing `text`
/// whenever `response` has keyboard focus or pointer hover.
pub fn focus_hover_disclosure(
    ui: &egui::Ui,
    response: &egui::Response,
    text: &str,
    p: ThemePalette,
) {
    focus_hover_disclosure_ctx(ui.ctx(), response, text, p);
}

/// Same as [`focus_hover_disclosure`], taking `&egui::Context` directly (useful when
/// only a `Response` is in scope, such as `egui_extras::TableRow::col` return values).
pub fn focus_hover_disclosure_ctx(
    ctx: &egui::Context,
    response: &egui::Response,
    text: &str,
    p: ThemePalette,
) {
    if text.trim().is_empty() {
        return;
    }
    let trigger_id = response.id;

    let (was_dismissed, popup_was_hovered) = ctx.data(|d| {
        d.get_temp::<DisclosureState>(state_id())
            .map(|s| {
                (
                    s.dismissed_id == Some(trigger_id),
                    s.popup_hovered_id == Some(trigger_id),
                )
            })
            .unwrap_or((false, false))
    });

    let is_focused = response.has_focus();
    let triggered = is_focused || response.hovered() || popup_was_hovered;
    if !triggered {
        ctx.data_mut(|d| {
            let st = d.get_temp_mut_or_default::<DisclosureState>(state_id());
            if st.dismissed_id == Some(trigger_id) {
                st.dismissed_id = None;
            }
            if st.active_id == Some(trigger_id) {
                st.active_id = None;
                st.active_was_focused = false;
            }
            if st.popup_hovered_id == Some(trigger_id) {
                st.popup_hovered_id = None;
            }
        });
        return;
    }

    if was_dismissed {
        return;
    }

    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<DisclosureState>(state_id());
        st.active_id = Some(trigger_id);
        st.active_was_focused = is_focused;
    });

    let screen = ctx.screen_rect();
    let origin = disclosure_origin(response.rect, screen);
    let max_w = (screen.width() - 24.0).clamp(180.0, 420.0);

    let area_resp = egui::Area::new(trigger_id.with("abdm_disclosure_popup"))
        .order(Order::Tooltip)
        .fixed_pos(origin)
        .constrain(true)
        .interactable(true)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.surface_elevated)
                .stroke(Stroke::new(1.0_f32, p.control_border))
                .corner_radius(CornerRadius::same(CONTAINER_CORNER_RADIUS))
                .inner_margin(egui::Margin::symmetric(10, 7))
                .shadow(egui::Shadow {
                    offset: [0, 4],
                    blur: 14,
                    spread: 0,
                    color: Color32::from_black_alpha(if p.is_light { 24 } else { 96 }),
                })
                .show(ui, |ui| {
                    ui.set_max_width(max_w);
                    ui.add(
                        egui::Label::new(RichText::new(text).small().color(p.on_surface)).wrap(),
                    );
                });
        })
        .response;

    let popup_hovered = area_resp.hovered();
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<DisclosureState>(state_id());
        if popup_hovered {
            st.popup_hovered_id = Some(trigger_id);
        } else if st.popup_hovered_id == Some(trigger_id) {
            st.popup_hovered_id = None;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{apply_theme, AppThemeKind};

    fn key_event(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn disclosure_opens_on_keyboard_focus_and_dismisses_on_escape_without_moving_focus() {
        let ctx = egui::Context::default();
        let p = apply_theme(&ctx, AppThemeKind::Dark);
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut target_id = Id::NULL;

        let run_frame = |events: Vec<egui::Event>,
                         request_focus: bool,
                         surrender_focus: bool,
                         out_id: &mut Id|
         -> bool {
            let mut escaped = false;
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                escaped = dismiss_active_disclosure_on_escape(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let resp = ui.add(
                        egui::Label::new("truncated...")
                            .sense(egui::Sense::focusable_noninteractive()),
                    );
                    *out_id = resp.id;
                    if request_focus {
                        resp.request_focus();
                    }
                    if surrender_focus {
                        resp.surrender_focus();
                    }
                    focus_hover_disclosure(ui, &resp, "Full untruncated diagnostic path", p);
                });
            });
            escaped
        };

        // Frame 1: focus the widget.
        run_frame(vec![], true, false, &mut target_id);
        // Frame 2: widget has focus -> disclosure becomes active.
        run_frame(vec![], false, false, &mut target_id);
        assert_eq!(ctx.memory(|m| m.focused()), Some(target_id));
        assert!(is_disclosure_active(&ctx, target_id));

        // Frame 3: press Escape -> disclosure dismisses, focus stays on target_id.
        let consumed = run_frame(
            vec![key_event(egui::Key::Escape)],
            false,
            false,
            &mut target_id,
        );
        assert!(consumed, "Escape must dismiss the active disclosure");
        assert!(!is_disclosure_active(&ctx, target_id));
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(target_id),
            "Escape must not move keyboard focus away from the trigger"
        );

        // Frame 4: still focused -> stays dismissed until blur+refocus.
        run_frame(vec![], false, false, &mut target_id);
        assert!(!is_disclosure_active(&ctx, target_id));

        // Frame 5-6: blur then refocus -> disclosure re-arms and opens again.
        run_frame(vec![], false, true, &mut target_id);
        run_frame(vec![], true, false, &mut target_id);
        run_frame(vec![], false, false, &mut target_id);
        assert!(is_disclosure_active(&ctx, target_id));
    }
}
