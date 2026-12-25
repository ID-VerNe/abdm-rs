use abdm_core::{
    ChecksumAlgorithm, ChecksumProgress, DownloadItem, FileChecksum, HttpDownloadCredentials,
    HttpDownloadItem,
};

use super::state::{ChecksumDialogState, ChecksumItemStatus, ChecksumWorkerEvent};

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
fn from_items_infers_algorithm_from_uniform_saved_checksum() {
    let md5_item = sample_item(1, "a.zip", Some(&format!("md5:{EMPTY_MD5}")));
    let state = ChecksumDialogState::from_items(vec![md5_item]);
    assert_eq!(state.algorithm, ChecksumAlgorithm::Md5);
    assert_eq!(state.items.len(), 1);
    assert_eq!(state.items[0].expected_input, format!("md5:{EMPTY_MD5}"));

    // Mixed saved algorithms fall back to default SHA-256.
    let mixed = vec![
        sample_item(1, "a.zip", Some(&format!("md5:{EMPTY_MD5}"))),
        sample_item(2, "b.zip", Some(&format!("sha256:{EMPTY_SHA256}"))),
    ];
    let mixed_state = ChecksumDialogState::from_items(mixed);
    assert_eq!(mixed_state.algorithm, ChecksumAlgorithm::Sha256);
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
fn editing_expected_input_reevaluates_live_and_tracks_saveability() {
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

    // Invalid string: does not match and cannot be saved.
    state.items[0].expected_input = "not-a-hash".to_string();
    state.items[0].reevaluate_match();
    assert_eq!(state.items[0].status, ChecksumItemStatus::DoesNotMatch);
    assert!(!state.items[0].can_save_expected());

    // Clearing returns to Computed.
    state.items[0].expected_input.clear();
    state.items[0].reevaluate_match();
    assert_eq!(state.items[0].status, ChecksumItemStatus::Computed);
}

#[test]
fn cancel_and_algorithm_switch_reset_state_cleanly() {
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
    state.set_algorithm(ChecksumAlgorithm::Sha512);
    assert_eq!(state.algorithm, ChecksumAlgorithm::Sha512);
    assert_eq!(state.items[0].status, ChecksumItemStatus::Idle);
    assert!(state.items[0].computed_hex.is_none());
}
