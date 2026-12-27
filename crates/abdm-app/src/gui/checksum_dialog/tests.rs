use abdm_core::{
    ChecksumAlgorithm, ChecksumProgress, DownloadItem, FileChecksum, HttpDownloadCredentials,
    HttpDownloadItem,
};
use tokio::sync::mpsc;

use super::state::{
    ChecksumAlgorithmMode, ChecksumDialogState, ChecksumItemStatus, ChecksumWorkerEvent,
};
use super::view::{render_item_card, CardAction};
use crate::i18n::{get, Locale};

const EMPTY_MD5: &str = "d41d8cd98f00b204e9800998ecf8427e";
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const OTHER_SHA256: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn sample_item(id: i64, name: &str, saved_checksum: Option<&str>) -> DownloadItem {
    let creds = HttpDownloadCredentials {
        link: format!("https://example.com/{name}"),
        headers: None,
        username: None,
        password: None,
        download_page: None,
        user_agent: None,
    };
    let mut item = DownloadItem::Http(HttpDownloadItem::from_credentials(creds, id, "/tmp", name));
    item.set_file_checksum(saved_checksum.map(ToString::to_string));
    item
}

#[test]
fn from_items_defaults_to_auto_and_resolves_per_item_algorithms() {
    let mixed = vec![
        sample_item(1, "a.zip", Some(&format!("md5:{EMPTY_MD5}"))),
        sample_item(2, "b.zip", Some(&format!("sha256:{EMPTY_SHA256}"))),
        sample_item(3, "c.zip", None),
    ];
    let mut state = ChecksumDialogState::from_items(mixed);
    assert_eq!(state.algorithm_mode, ChecksumAlgorithmMode::Auto);
    assert_eq!(state.items.len(), 3);
    assert_eq!(state.items[0].expected_input, format!("md5:{EMPTY_MD5}"));

    let (_tx, rx) = mpsc::unbounded_channel();
    let (_cancel, targets) = state.prepare_for_run(rx);
    assert_eq!(targets.len(), 3);
    assert_eq!(targets[0].0, 1);
    assert_eq!(targets[0].2, ChecksumAlgorithm::Md5);
    assert_eq!(targets[1].0, 2);
    assert_eq!(targets[1].2, ChecksumAlgorithm::Sha256);
    assert_eq!(targets[2].0, 3);
    assert_eq!(targets[2].2, ChecksumAlgorithm::Sha256);

    // Completing both saved items with their resolved algorithms reaches Matches in one run.
    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 1,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Md5,
            value: EMPTY_MD5.to_string(),
        },
    });
    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 2,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });
    state.apply_event(ChecksumWorkerEvent::BatchFinished);
    assert_eq!(state.items[0].status, ChecksumItemStatus::Matches);
    assert_eq!(state.items[1].status, ChecksumItemStatus::Matches);
    assert!(!state.is_running);
}

#[test]
fn worker_events_update_progress_match_mismatch_missing_and_error_states() {
    let items = vec![
        sample_item(1, "match.iso", Some(&format!("sha256:{EMPTY_SHA256}"))),
        sample_item(2, "mismatch.iso", Some(&format!("sha256:{OTHER_SHA256}"))),
        sample_item(3, "no_expected.iso", None),
        sample_item(4, "missing.iso", None),
        sample_item(5, "unreadable.iso", None),
    ];
    let mut state = ChecksumDialogState::from_items(items);
    state.is_running = true;

    state.apply_event(ChecksumWorkerEvent::Progress {
        id: 1,
        progress: ChecksumProgress {
            bytes_read: 50,
            total_bytes: 100,
            percent: 50,
        },
    });
    assert_eq!(
        state.items[0].status,
        ChecksumItemStatus::Checking {
            percent: 50,
            bytes_read: 50,
            total_bytes: 100,
        }
    );

    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 1,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });
    assert_eq!(state.items[0].status, ChecksumItemStatus::Matches);

    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 2,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });
    assert_eq!(state.items[1].status, ChecksumItemStatus::DoesNotMatch);

    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 3,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });
    assert_eq!(state.items[2].status, ChecksumItemStatus::Computed);
    assert_eq!(state.items[2].computed_hex.as_deref(), Some(EMPTY_SHA256));

    state.apply_event(ChecksumWorkerEvent::MissingFile { id: 4 });
    assert_eq!(state.items[3].status, ChecksumItemStatus::MissingFile);

    state.apply_event(ChecksumWorkerEvent::Error {
        id: 5,
        message: "permission denied".to_string(),
    });
    assert_eq!(
        state.items[4].status,
        ChecksumItemStatus::Error("permission denied".to_string())
    );

    state.apply_event(ChecksumWorkerEvent::BatchFinished);
    assert!(!state.is_running);
}

#[test]
fn editing_expected_input_handles_match_algorithm_mismatch_and_invalid_without_false_failure() {
    let mut state = ChecksumDialogState::from_items(vec![sample_item(1, "file.bin", None)]);
    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 1,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });
    assert_eq!(state.items[0].status, ChecksumItemStatus::Computed);
    assert!(!state.items[0].can_save_expected());

    // Paste uppercase raw hex with whitespace: matches live and becomes saveable.
    state.items[0].expected_input = format!("  {}  ", EMPTY_SHA256.to_uppercase());
    state.items[0].reevaluate_match();
    assert_eq!(state.items[0].status, ChecksumItemStatus::Matches);
    assert!(state.items[0].can_save_expected());

    // Pasting a valid MD5 hash against a computed SHA-256 digest triggers AlgorithmMismatch.
    state.items[0].expected_input = EMPTY_MD5.to_string();
    state.items[0].reevaluate_match();
    assert_eq!(
        state.items[0].status,
        ChecksumItemStatus::AlgorithmMismatch {
            expected: ChecksumAlgorithm::Md5,
            computed: ChecksumAlgorithm::Sha256,
        }
    );
    assert!(state.items[0].can_save_expected());

    // Invalid/partial string stays in Computed (never red DoesNotMatch) and cannot be saved.
    state.items[0].expected_input = "not-a-hash".to_string();
    state.items[0].reevaluate_match();
    assert_eq!(state.items[0].status, ChecksumItemStatus::Computed);
    assert!(!state.items[0].can_save_expected());

    // Clearing returns to Computed.
    state.items[0].expected_input.clear();
    state.items[0].reevaluate_match();
    assert_eq!(state.items[0].status, ChecksumItemStatus::Computed);
}

#[test]
fn single_item_recheck_targets_only_requested_item_without_clearing_others() {
    let items = vec![
        sample_item(1, "first.bin", Some(&format!("sha256:{EMPTY_SHA256}"))),
        sample_item(2, "second.bin", Some(&format!("md5:{EMPTY_MD5}"))),
    ];
    let mut state = ChecksumDialogState::from_items(items);

    // Suppose both were hashed with SHA-256 (e.g. Fixed(Sha256)).
    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 1,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });
    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 2,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });
    assert_eq!(state.items[0].status, ChecksumItemStatus::Matches);
    assert_eq!(
        state.items[1].status,
        ChecksumItemStatus::AlgorithmMismatch {
            expected: ChecksumAlgorithm::Md5,
            computed: ChecksumAlgorithm::Sha256,
        }
    );

    // Re-checking item 2 with MD5 resets only item 2 and leaves item 1 intact.
    let (_tx, rx) = mpsc::unbounded_channel();
    let (_cancel, target) = state
        .prepare_for_single_item_run(2, ChecksumAlgorithm::Md5, rx)
        .expect("single-item re-check should start when idle");
    assert_eq!(target.0, 2);
    assert_eq!(target.2, ChecksumAlgorithm::Md5);
    assert!(state.is_running);
    assert_eq!(state.items[0].status, ChecksumItemStatus::Matches);
    assert_eq!(state.items[0].computed_hex.as_deref(), Some(EMPTY_SHA256));
    assert_eq!(state.items[1].status, ChecksumItemStatus::Idle);
    assert!(state.items[1].computed_hex.is_none());

    // While running, a second single-item re-check is ignored.
    let (_tx2, rx2) = mpsc::unbounded_channel();
    assert!(state
        .prepare_for_single_item_run(1, ChecksumAlgorithm::Sha256, rx2)
        .is_none());

    // Completing item 2 with MD5 updates item 2 to Matches.
    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 2,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Md5,
            value: EMPTY_MD5.to_string(),
        },
    });
    state.apply_event(ChecksumWorkerEvent::BatchFinished);
    assert!(!state.is_running);
    assert_eq!(state.items[0].status, ChecksumItemStatus::Matches);
    assert_eq!(state.items[1].status, ChecksumItemStatus::Matches);
}

#[test]
fn cancel_and_algorithm_mode_switch_reset_state_cleanly() {
    let mut state = ChecksumDialogState::from_items(vec![sample_item(1, "file.bin", None)]);
    state.is_running = true;
    state.apply_event(ChecksumWorkerEvent::Progress {
        id: 1,
        progress: ChecksumProgress {
            bytes_read: 10,
            total_bytes: 100,
            percent: 10,
        },
    });
    state.apply_event(ChecksumWorkerEvent::Canceled { id: 1 });
    state.apply_event(ChecksumWorkerEvent::BatchFinished);
    assert!(!state.is_running);
    assert_eq!(state.items[0].status, ChecksumItemStatus::Idle);

    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 1,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });
    state.set_algorithm_mode(ChecksumAlgorithmMode::Fixed(ChecksumAlgorithm::Sha512));
    assert_eq!(
        state.algorithm_mode,
        ChecksumAlgorithmMode::Fixed(ChecksumAlgorithm::Sha512)
    );
    assert_eq!(state.items[0].status, ChecksumItemStatus::Idle);
    assert!(state.items[0].computed_hex.is_none());

    // Switching back to Fixed(Sha512) while running is a no-op.
    state.is_running = true;
    state.set_algorithm_mode(ChecksumAlgorithmMode::Auto);
    assert_eq!(
        state.algorithm_mode,
        ChecksumAlgorithmMode::Fixed(ChecksumAlgorithm::Sha512)
    );
}

#[test]
fn render_item_card_displays_inline_algorithm_and_mismatch_recheck_button() {
    for locale in [Locale::En, Locale::ZhCn] {
        let s = get(locale);
        let ctx = egui::Context::default();
        let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
        let mut state = ChecksumDialogState::from_items(vec![sample_item(
            7,
            "release.iso",
            Some(&format!("md5:{EMPTY_MD5}")),
        )]);
        state.apply_event(ChecksumWorkerEvent::Completed {
            id: 7,
            checksum: FileChecksum {
                algorithm: ChecksumAlgorithm::Sha256,
                value: EMPTY_SHA256.to_string(),
            },
        });
        assert_eq!(
            state.items[0].status,
            ChecksumItemStatus::AlgorithmMismatch {
                expected: ChecksumAlgorithm::Md5,
                computed: ChecksumAlgorithm::Sha256,
            }
        );

        let mut actions = Vec::new();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(680.0, 480.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_item_card(ui, 0, &mut state.items[0], false, s, p, &mut actions);
                });
            },
        );

        let rendered_texts: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        let joined = rendered_texts.join("\n");
        let expected_computed = format!("{} (SHA-256)", s.checksum.computed_label);
        assert!(
            joined.contains(&expected_computed),
            "locale={locale:?} should show inline computed algorithm '{expected_computed}' in:\n{joined}"
        );
        assert!(
            joined.contains(s.checksum.status_algorithm_mismatch),
            "locale={locale:?} should show algorithm mismatch badge"
        );
        let recheck_btn = s.fmt_checksum_recheck_with("MD5");
        assert!(
            joined.contains(&recheck_btn),
            "locale={locale:?} should show re-check button '{recheck_btn}'"
        );
        assert!(actions.is_empty());
    }
}

#[test]
fn clicking_mismatch_recheck_button_emits_single_item_recheck_action() {
    let s = get(Locale::En);
    let ctx = egui::Context::default();
    let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
    let mut state = ChecksumDialogState::from_items(vec![sample_item(
        9,
        "archive.tar.gz",
        Some(&format!("md5:{EMPTY_MD5}")),
    )]);
    state.apply_event(ChecksumWorkerEvent::Completed {
        id: 9,
        checksum: FileChecksum {
            algorithm: ChecksumAlgorithm::Sha256,
            value: EMPTY_SHA256.to_string(),
        },
    });

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(680.0, 480.0));
    let recheck_label = s.fmt_checksum_recheck_with("MD5");

    // Frame 1: locate the Re-check button text position.
    let mut actions = Vec::new();
    let out1 = ctx.run(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_item_card(ui, 0, &mut state.items[0], false, s, p, &mut actions);
            });
        },
    );
    let btn_pos = out1
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == recheck_label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("should find Re-check with MD5 button");

    // Frame 2 + 3: click the button.
    let click_events = |pressed: bool| {
        vec![
            egui::Event::PointerMoved(btn_pos),
            egui::Event::PointerButton {
                pos: btn_pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            },
        ]
    };
    for pressed in [true, false] {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: click_events(pressed),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_item_card(ui, 0, &mut state.items[0], false, s, p, &mut actions);
                });
            },
        );
    }

    assert_eq!(
        actions,
        vec![CardAction::RecheckItem {
            id: 9,
            algorithm: ChecksumAlgorithm::Md5,
        }]
    );
}
