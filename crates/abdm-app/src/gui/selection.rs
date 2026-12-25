use std::collections::HashSet;

use abdm_core::DownloadId;
use egui::{Pos2, Rect};

use super::state::next_row_selection;
use super::widgets::SelectGesture;

const MARQUEE_DRAG_THRESHOLD: f32 = 5.0;

/// Whether a primary click that egui resolved to the results background (i.e.
/// no row cell, scrollbar, header control or resize handle claimed it) should
/// clear the current selection. Additive clicks, gestures whose press began on
/// a row band (including its painted spacing), marquee drags that already
/// changed the selection, and clicks while a dialog is open never clear.
pub(super) fn should_clear_on_blank_click(
    blank_clicked: bool,
    press_on_row: bool,
    marquee_was_dragging: bool,
    additive: bool,
    dialog_open: bool,
) -> bool {
    blank_clicked && !press_on_row && !marquee_was_dragging && !additive && !dialog_open
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PointerSelectionInput {
    pub pos: Option<Pos2>,
    pub pressed: bool,
    pub down: bool,
    pub released: bool,
    pub additive: bool,
    pub other_drag_active: bool,
}

#[derive(Debug, Clone)]
struct MarqueeState {
    start: Pos2,
    current: Pos2,
    additive: bool,
    moved: bool,
    initial_selection: HashSet<DownloadId>,
}

impl MarqueeState {
    fn rect(&self) -> Rect {
        Rect::from_two_pos(self.start, self.current)
    }

    fn distance(&self) -> f32 {
        self.start.distance(self.current)
    }
}

#[derive(Debug, Default)]
pub(super) struct SelectionState {
    ids: HashSet<DownloadId>,
    anchor: Option<DownloadId>,
    lead: Option<DownloadId>,
    marquee: Option<MarqueeState>,
}

impl SelectionState {
    pub fn contains(&self, id: DownloadId) -> bool {
        self.ids.contains(&id)
    }

    pub fn lead(&self) -> Option<DownloadId> {
        self.lead
    }

    #[cfg(test)]
    pub fn ids(&self) -> &HashSet<DownloadId> {
        &self.ids
    }

    pub fn select_single(&mut self, id: DownloadId) {
        self.ids.clear();
        self.ids.insert(id);
        self.anchor = Some(id);
        self.lead = Some(id);
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
        self.lead = None;
    }

    /// Drops selected rows that are no longer part of the current filtered view.
    pub fn retain_visible(&mut self, visible: &[DownloadId]) {
        let visible_set: HashSet<DownloadId> = visible.iter().copied().collect();
        self.ids.retain(|id| visible_set.contains(id));
        if self.anchor.is_some_and(|id| !visible_set.contains(&id)) {
            self.anchor = None;
        }
        if self.lead.is_some_and(|id| !visible_set.contains(&id)) {
            self.lead = None;
        }
        if self.lead.is_none() {
            self.lead = visible.iter().find(|id| self.ids.contains(id)).copied();
        }
        if self.anchor.is_none() {
            self.anchor = self.lead;
        }
    }

    pub fn remove(&mut self, id: DownloadId) {
        self.ids.remove(&id);
        if self.anchor == Some(id) {
            self.anchor = None;
        }
        if self.lead == Some(id) {
            self.lead = None;
        }
    }

    pub fn apply_click(&mut self, visible: &[DownloadId], id: DownloadId, gesture: SelectGesture) {
        let Some(click_idx) = visible.iter().position(|&candidate| candidate == id) else {
            self.select_single(id);
            return;
        };

        match gesture {
            SelectGesture::Replace => self.select_single(id),
            SelectGesture::Toggle => {
                if !self.ids.remove(&id) {
                    self.ids.insert(id);
                }
                self.anchor = Some(id);
                self.lead = Some(id);
            }
            SelectGesture::Range | SelectGesture::RangeToggle => {
                let anchor = self.anchor.unwrap_or(id);
                let anchor_idx = visible
                    .iter()
                    .position(|&candidate| candidate == anchor)
                    .unwrap_or(click_idx);
                let (lo, hi) = if anchor_idx <= click_idx {
                    (anchor_idx, click_idx)
                } else {
                    (click_idx, anchor_idx)
                };
                let range: HashSet<DownloadId> = visible[lo..=hi].iter().copied().collect();
                if matches!(gesture, SelectGesture::RangeToggle) {
                    self.ids.extend(range);
                } else {
                    self.ids = range;
                }
                self.anchor = Some(anchor);
                self.lead = Some(id);
            }
        }
    }

    pub fn select_all_visible(&mut self, visible: &[DownloadId]) {
        self.ids = visible.iter().copied().collect();
        self.anchor = visible.first().copied();
        self.lead = visible.last().copied();
    }

    /// Moves the keyboard cursor; returns the newly focused row id for scrolling.
    pub fn move_cursor(
        &mut self,
        visible: &[DownloadId],
        up: bool,
        extend_range: bool,
    ) -> Option<DownloadId> {
        if visible.is_empty() {
            return None;
        }
        let current_idx = self
            .lead
            .or(self.anchor)
            .and_then(|id| visible.iter().position(|&candidate| candidate == id));
        let next_idx = next_row_selection(current_idx, visible.len(), up)?;
        let next_id = visible[next_idx];

        if extend_range {
            let anchor = self.anchor.unwrap_or(next_id);
            let anchor_idx = visible
                .iter()
                .position(|&candidate| candidate == anchor)
                .unwrap_or(next_idx);
            let (lo, hi) = if anchor_idx <= next_idx {
                (anchor_idx, next_idx)
            } else {
                (next_idx, anchor_idx)
            };
            self.ids = visible[lo..=hi].iter().copied().collect();
            self.anchor = Some(anchor);
            self.lead = Some(next_id);
        } else {
            self.select_single(next_id);
        }
        Some(next_id)
    }

    pub fn is_marquee_dragging(&self) -> bool {
        self.marquee.as_ref().is_some_and(|marquee| marquee.moved)
    }

    pub fn cancel_marquee(&mut self) {
        self.marquee = None;
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Handles primary-button press/move/release inside the results canvas
    /// (the viewport below the table header, including blank space below the
    /// rows). Returns the rectangle to paint this frame while a marquee is
    /// visibly active. Clearing the selection on a blank click is decided by
    /// the caller via [`should_clear_on_blank_click`].
    pub fn handle_pointer(
        &mut self,
        canvas_rect: Rect,
        row_rects: &[(DownloadId, Rect)],
        visible: &[DownloadId],
        input: PointerSelectionInput,
    ) -> Option<Rect> {
        let Some(pos) = input.pos else {
            return self
                .marquee
                .as_ref()
                .filter(|m| m.moved)
                .map(|m| m.rect().intersect(canvas_rect));
        };

        if self.marquee.is_none() {
            if input.pressed && canvas_rect.contains(pos) && !input.other_drag_active {
                let initial_selection = self.ids.clone();
                self.marquee = Some(MarqueeState {
                    start: pos,
                    current: pos,
                    additive: input.additive,
                    moved: false,
                    initial_selection,
                });
            }
            return None;
        }

        if input.other_drag_active && !self.is_marquee_dragging() {
            self.marquee = None;
            return None;
        }

        if !input.down && !input.released {
            self.marquee = None;
            return None;
        }

        let marquee_rect = {
            let marquee = self.marquee.as_mut().expect("checked above");
            marquee.current = pos;
            if !marquee.moved && marquee.distance() >= MARQUEE_DRAG_THRESHOLD {
                marquee.moved = true;
            }
            if marquee.moved {
                Some(marquee.rect())
            } else {
                None
            }
        };
        let Some(marquee_rect) = marquee_rect else {
            if input.released {
                self.marquee = None;
            }
            return None;
        };

        let hits: HashSet<DownloadId> = row_rects
            .iter()
            .filter(|(_, row_rect)| row_rect.intersects(marquee_rect))
            .map(|(id, _)| *id)
            .collect();
        let additive_base = self
            .marquee
            .as_ref()
            .filter(|marquee| marquee.additive)
            .map(|marquee| marquee.initial_selection.clone())
            .unwrap_or_default();
        let mut next: HashSet<DownloadId> = additive_base;
        next.extend(hits);
        self.ids = next;
        self.anchor = visible.iter().find(|id| self.ids.contains(id)).copied();
        self.lead = visible
            .iter()
            .rev()
            .find(|id| self.ids.contains(id))
            .copied()
            .or(self.anchor);

        if input.released {
            self.marquee = None;
            None
        } else {
            Some(marquee_rect.intersect(canvas_rect))
        }
    }
}

#[cfg(test)]
mod tests;
