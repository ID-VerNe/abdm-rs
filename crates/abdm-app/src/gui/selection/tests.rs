use super::*;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(Pos2::new(x, y), egui::vec2(w, h))
}

#[test]
fn click_replaces_and_toggle_adds_or_removes() {
    let mut state = SelectionState::default();
    let visible = [1, 2, 3];
    state.apply_click(&visible, 1, SelectGesture::Replace);
    assert_eq!(state.ids(), &HashSet::from([1]));
    state.apply_click(&visible, 3, SelectGesture::Toggle);
    assert_eq!(state.ids(), &HashSet::from([1, 3]));
    assert_eq!(state.lead(), Some(3));
    state.apply_click(&visible, 1, SelectGesture::Toggle);
    assert_eq!(state.ids(), &HashSet::from([3]));
}

#[test]
fn shift_click_selects_range_from_anchor_both_directions() {
    let mut state = SelectionState::default();
    let visible = [10, 20, 30, 40];
    state.apply_click(&visible, 20, SelectGesture::Replace);
    state.apply_click(&visible, 40, SelectGesture::Range);
    assert_eq!(state.ids(), &HashSet::from([20, 30, 40]));
    assert_eq!(state.anchor, Some(20));
    assert_eq!(state.lead(), Some(40));

    state.apply_click(&visible, 10, SelectGesture::Range);
    assert_eq!(state.ids(), &HashSet::from([10, 20]));
}

#[test]
fn keyboard_navigation_replaces_or_extends_from_anchor() {
    let mut state = SelectionState::default();
    let visible = [1, 2, 3];
    assert_eq!(state.move_cursor(&visible, false, false), Some(1));
    assert_eq!(state.move_cursor(&visible, false, true), Some(2));
    assert_eq!(state.ids(), &HashSet::from([1, 2]));
    assert_eq!(state.move_cursor(&visible, false, true), Some(3));
    assert_eq!(state.ids(), &HashSet::from([1, 2, 3]));
    assert_eq!(state.move_cursor(&visible, true, false), Some(2));
    assert_eq!(state.ids(), &HashSet::from([2]));
}

#[test]
fn marquee_selects_intersecting_rows_and_supports_additive_drag() {
    let mut state = SelectionState::default();
    state.select_single(1);
    let body = rect(0.0, 0.0, 400.0, 200.0);
    let rows = [
        (1, rect(0.0, 0.0, 400.0, 32.0)),
        (2, rect(0.0, 32.0, 400.0, 32.0)),
        (3, rect(0.0, 64.0, 400.0, 32.0)),
    ];
    let visible = [1, 2, 3];

    let press = PointerSelectionInput {
        pos: Some(Pos2::new(20.0, 10.0)),
        pressed: true,
        down: true,
        released: false,
        additive: false,
        other_drag_active: false,
    };
    assert!(state.handle_pointer(body, &rows, &visible, press).is_none());
    assert!(!state.is_marquee_dragging());

    let drag = PointerSelectionInput {
        pos: Some(Pos2::new(120.0, 90.0)),
        pressed: false,
        down: true,
        released: false,
        additive: false,
        other_drag_active: false,
    };
    let painted = state.handle_pointer(body, &rows, &visible, drag);
    assert!(painted.is_some());
    assert!(state.is_marquee_dragging());
    assert_eq!(state.ids(), &HashSet::from([1, 2, 3]));

    let release = PointerSelectionInput {
        pos: Some(Pos2::new(120.0, 50.0)),
        pressed: false,
        down: false,
        released: true,
        additive: false,
        other_drag_active: false,
    };
    assert!(state
        .handle_pointer(body, &rows, &visible, release)
        .is_none());
    assert!(!state.is_marquee_dragging());
    assert_eq!(state.ids(), &HashSet::from([1, 2]));

    state.select_single(3);
    let press_additive = PointerSelectionInput {
        additive: true,
        ..press
    };
    state.handle_pointer(body, &rows, &visible, press_additive);
    let drag_additive = PointerSelectionInput {
        additive: true,
        ..drag
    };
    state.handle_pointer(body, &rows, &visible, drag_additive);
    let release_additive = PointerSelectionInput {
        additive: true,
        ..release
    };
    state.handle_pointer(body, &rows, &visible, release_additive);
    assert_eq!(state.ids(), &HashSet::from([1, 2, 3]));
}

#[test]
fn marquee_without_movement_keeps_selection_for_normal_click() {
    let mut state = SelectionState::default();
    state.select_single(1);
    let body = rect(0.0, 0.0, 400.0, 200.0);
    let rows = [
        (1, rect(0.0, 0.0, 400.0, 32.0)),
        (2, rect(0.0, 32.0, 400.0, 32.0)),
    ];
    let visible = [1, 2];
    state.handle_pointer(
        body,
        &rows,
        &visible,
        PointerSelectionInput {
            pos: Some(Pos2::new(20.0, 40.0)),
            pressed: true,
            down: true,
            released: false,
            additive: false,
            other_drag_active: false,
        },
    );
    state.handle_pointer(
        body,
        &rows,
        &visible,
        PointerSelectionInput {
            pos: Some(Pos2::new(21.0, 40.0)),
            pressed: false,
            down: false,
            released: true,
            additive: false,
            other_drag_active: false,
        },
    );
    assert_eq!(state.ids(), &HashSet::from([1]));
    assert!(!state.is_marquee_dragging());
}

#[test]
fn escape_clear_reports_empty() {
    let mut state = SelectionState::default();
    assert!(state.is_empty());
    state.select_single(7);
    assert!(!state.is_empty());
    state.clear();
    assert!(state.is_empty());
}

#[test]
fn blank_click_clears_only_for_plain_click_on_empty_background() {
    // (blank_clicked, press_on_row, marquee_was_dragging, additive, dialog_open)
    let cases = [
        ((false, false, false, false, false), false),
        ((true, false, false, false, false), true),
        ((true, true, false, false, false), false),
        ((true, false, true, false, false), false),
        ((true, false, false, true, false), false),
        ((true, false, false, false, true), false),
    ];
    for ((clicked, on_row, marquee, additive, dialog), expected) in cases {
        assert_eq!(
            should_clear_on_blank_click(clicked, on_row, marquee, additive, dialog),
            expected,
            "clicked={clicked} on_row={on_row} marquee={marquee} additive={additive} dialog={dialog}"
        );
    }
}

#[test]
fn marquee_starts_from_blank_canvas_below_rows() {
    let mut state = SelectionState::default();
    state.select_single(1);
    let canvas = rect(0.0, 0.0, 400.0, 300.0);
    let rows = [
        (1, rect(0.0, 0.0, 400.0, 32.0)),
        (2, rect(0.0, 38.0, 400.0, 32.0)),
        (3, rect(0.0, 76.0, 400.0, 32.0)),
    ];
    let visible = [1, 2, 3];

    let painted = state.handle_pointer(
        canvas,
        &rows,
        &visible,
        PointerSelectionInput {
            pos: Some(Pos2::new(20.0, 200.0)),
            pressed: true,
            down: true,
            released: false,
            additive: false,
            other_drag_active: false,
        },
    );
    assert!(painted.is_none());
    assert!(!state.is_marquee_dragging());

    let painted = state.handle_pointer(
        canvas,
        &rows,
        &visible,
        PointerSelectionInput {
            pos: Some(Pos2::new(20.0, 50.0)),
            pressed: false,
            down: true,
            released: false,
            additive: false,
            other_drag_active: false,
        },
    );
    assert!(painted.is_some());
    assert!(state.is_marquee_dragging());
    assert_eq!(state.ids(), &HashSet::from([2, 3]));

    state.handle_pointer(
        canvas,
        &rows,
        &visible,
        PointerSelectionInput {
            pos: Some(Pos2::new(20.0, 50.0)),
            pressed: false,
            down: false,
            released: true,
            additive: false,
            other_drag_active: false,
        },
    );
    assert!(!state.is_marquee_dragging());
    assert_eq!(state.ids(), &HashSet::from([2, 3]));
}

#[test]
fn blank_press_without_movement_leaves_selection_to_click_handler() {
    let mut state = SelectionState::default();
    state.select_single(1);
    let canvas = rect(0.0, 0.0, 400.0, 300.0);
    let rows = [
        (1, rect(0.0, 0.0, 400.0, 32.0)),
        (2, rect(0.0, 38.0, 400.0, 32.0)),
    ];
    let visible = [1, 2];
    state.handle_pointer(
        canvas,
        &rows,
        &visible,
        PointerSelectionInput {
            pos: Some(Pos2::new(20.0, 200.0)),
            pressed: true,
            down: true,
            released: false,
            additive: false,
            other_drag_active: false,
        },
    );
    state.handle_pointer(
        canvas,
        &rows,
        &visible,
        PointerSelectionInput {
            pos: Some(Pos2::new(21.0, 200.0)),
            pressed: false,
            down: false,
            released: true,
            additive: false,
            other_drag_active: false,
        },
    );
    assert_eq!(state.ids(), &HashSet::from([1]));
    assert!(!state.is_marquee_dragging());
}

#[test]
fn retain_visible_and_remove_keep_anchor_and_lead_consistent() {
    let mut state = SelectionState::default();
    state.select_all_visible(&[1, 2, 3]);
    state.retain_visible(&[2, 3]);
    assert_eq!(state.ids(), &HashSet::from([2, 3]));
    assert_eq!(state.lead(), Some(3));
    state.remove(3);
    assert_eq!(state.ids(), &HashSet::from([2]));
    assert_eq!(state.lead(), None);
}
