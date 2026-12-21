//! A stick rekordbox exported from its iTunes view, synced from here for the
//! first time. Its rows carry the library's `masterDbId`, but about half of
//! them a `masterContentId` the library does not have, for files the library
//! holds as other tracks [OBS: a user's stick, 2026-12-21: 1,790 of 3,544
//! rows]. Matched by master ids alone, the sync kept those rows as the
//! stick's and copied each of their tracks again beside its own file
//! (`02 By Your Side-4140.m4a`, byte-identical), 5,334 tracks instead of
//! 3,544.
//!
//! Every stick here is written by the export pipeline into a temporary
//! directory; nothing touches a real device.
#![allow(clippy::pedantic, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeSet;
use std::path::Path;

use rbl_export::device_library::{self, Format};
use rbl_export::{SourcePlaylist, SourceTrack};

const DB_ID: u64 = 194_384;

/// The content ids rekordbox wrote for half of the stick's rows: none of them
/// is a library track's.
const FOREIGN: [u64; 2] = [26_999, 27_037];

fn track(dir: &Path, id: u64) -> SourceTrack {
    let path = dir.join(format!("0{id} By Your Side.m4a"));
    std::fs::write(&path, vec![id as u8; 2048]).unwrap();
    SourceTrack {
        id,
        source_path: path,
        title: format!("Track {id}"),
        artist: "50 Hz".into(),
        album: "By Your Side - Single".into(),
        bpm_x100: 15_000,
        duration_sec: 200,
        analysis: vec![("DAT".into(), rbl_anlz::AnlzBuilder::new().path("/x.m4a").finish())],
        ..SourceTrack::default()
    }
}

fn source(db_id: u64) -> rbl_export::SyncSource {
    rbl_export::SyncSource { db_id, ..Default::default() }
}

fn sync_to(dest: &Path, tracks: &[SourceTrack], playlists: &[SourcePlaylist]) -> rbl_export::ExportReport {
    rbl_export::export_full(dest, tracks, playlists, &[], None, Some(&source(DB_ID)), &mut |_| {}).unwrap()
}

fn set(tracks: &[SourceTrack]) -> Vec<SourcePlaylist> {
    vec![SourcePlaylist { id: 10, name: "Ranky HS Eupho".into(), track_indices: (0..tracks.len()).collect(), ..Default::default() }]
}

/// The library's tracks 1 to 3, and a stick holding their files that names
/// track 1 by its id and tracks 2 and 3 by [`FOREIGN`] ids, with this
/// library's DB id on every row. Neither rbxport's record nor a sync record
/// is left on it: rekordbox's names its iTunes playlists by iTunes ids only.
fn itunes_stick(src: &Path, dest: &Path) -> Vec<SourceTrack> {
    let library: Vec<SourceTrack> = (1..=3).map(|id| track(src, id)).collect();
    let mut exported = library.clone();
    exported[1].id = FOREIGN[0];
    exported[2].id = FOREIGN[1];
    sync_to(dest, &exported, &set(&exported));
    std::fs::remove_file(rbl_export::Manifest::path(dest)).unwrap();
    for file in rbl_export::sync_record::FILES {
        std::fs::remove_file(dest.join(file)).unwrap();
    }
    let masters: BTreeSet<u64> = rows(dest).iter().map(|t| t.master_content_id).collect();
    assert_eq!(masters, BTreeSet::from([1, FOREIGN[0], FOREIGN[1]]));
    library
}

fn rows(dest: &Path) -> Vec<device_library::Track> {
    let legacy = device_library::read(dest, Format::DeviceLibrary).unwrap().tracks;
    let one = device_library::read(dest, Format::OneLibrary).unwrap().tracks;
    assert_eq!(legacy.len(), one.len(), "both libraries hold the same tracks");
    legacy
}

fn audio_files(dest: &Path) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()).filter(|e| !common::is_os_metadata(&e.file_name())) {
            let path = entry.path();
            if path.is_dir() { walk(&path, out) } else { out.push(path.to_string_lossy().into_owned()) }
        }
    }
    let mut out = Vec::new();
    walk(&dest.join("Contents"), &mut out);
    out.sort();
    out
}

fn preview(dest: &Path, tracks: &[SourceTrack], playlists: &[SourcePlaylist]) -> rbl_export::plan::SyncPlan {
    let source = source(DB_ID);
    rbl_export::plan::preview(dest, tracks, playlists, &[], &rbl_export::ExportOptions { sync: Some(&source), ..Default::default() }).unwrap()
}

#[test]
fn a_stick_copy_with_a_foreign_content_id_is_kept_rather_than_copied_again() {
    let (src, dest) = (tempfile::tempdir().unwrap(), common::stick());
    let tracks = itunes_stick(src.path(), dest.path());
    let files = audio_files(dest.path());
    let playlists = set(&tracks);

    let plan = preview(dest.path(), &tracks, &playlists);
    assert_eq!((plan.estimate.copy_bytes, plan.estimate.tracks_new, plan.estimate.tracks_kept), (0, 0, 3), "nothing to add: {:?}", plan.estimate);

    let report = sync_to(dest.path(), &tracks, &playlists);
    assert_eq!((report.bytes_copied, report.tracks_added, report.reused), (0, 0, 3));
    // Each copy is compared with its source once, whichever way its row was
    // found, and hashed once for the record: no second comparison.
    assert!(report.metrics.audio_bytes_read <= 3 * 3 * 2048, "{:?}", report.metrics);
    assert_eq!(audio_files(dest.path()), files, "no second copy beside the stick's");
    let after = rows(dest.path());
    assert_eq!(after.len(), 3);
    let masters: BTreeSet<(u64, u64)> = after.iter().map(|t| (t.master_db_id, t.master_content_id)).collect();
    assert_eq!(masters, BTreeSet::from([(DB_ID, 1), (DB_ID, 2), (DB_ID, 3)]), "the rows now name the library's tracks");
    let ids: BTreeSet<u32> = after.iter().map(|t| t.id).collect();
    for node in device_library::read(dest.path(), Format::DeviceLibrary).unwrap().nodes {
        assert!(node.tracks.iter().all(|id| ids.contains(id)), "playlist {} names only the stick's three tracks", node.name);
    }
    assert!(rbl_export::verify_databases(dest.path()).unwrap().errors.is_empty());

    // From now on by its master ids and record: nothing is read or copied.
    let again = sync_to(dest.path(), &tracks, &playlists);
    assert_eq!((again.bytes_copied, again.tracks_added), (0, 0));
    assert_eq!(again.metrics.audio_bytes_read, 0, "a re-sync reads no audio");
    assert_eq!(rows(dest.path()).len(), 3);
    assert_eq!(audio_files(dest.path()), files);
}

#[test]
fn a_stick_copy_of_the_same_size_with_other_bytes_is_kept_and_the_track_copied() {
    let (src, dest) = (tempfile::tempdir().unwrap(), common::stick());
    let tracks = itunes_stick(src.path(), dest.path());
    let theirs = rows(dest.path()).into_iter().find(|t| t.master_content_id == FOREIGN[0]).unwrap();
    let their_file = dest.path().join(theirs.path.trim_start_matches('/'));
    std::fs::write(&their_file, vec![0xAB_u8; 2048]).unwrap();
    let playlists = set(&tracks);

    // A preview reads no audio: a copy of the right size may be kept, and the
    // estimate says it is not sure.
    let plan = preview(dest.path(), &tracks, &playlists);
    assert_eq!(plan.estimate.uncertain_adoption_bytes, 3 * 2048);

    let report = sync_to(dest.path(), &tracks, &playlists);
    assert_eq!(report.bytes_copied, 2048, "only track 2 is copied");
    let after = rows(dest.path());
    assert_eq!(after.len(), 4, "the stick keeps its own track and gains the library's");
    let kept = after.iter().find(|t| t.id == theirs.id).expect("the stick's row stays");
    assert_eq!((kept.path.as_str(), kept.master_content_id), (theirs.path.as_str(), FOREIGN[0]));
    assert_eq!(std::fs::read(&their_file).unwrap(), vec![0xAB_u8; 2048], "its file is left as it was");
    let added = after.iter().find(|t| t.master_content_id == 2).expect("track 2 is the library's");
    assert_ne!(added.path, theirs.path);
    assert_eq!(std::fs::read(dest.path().join(added.path.trim_start_matches('/'))).unwrap(), vec![2_u8; 2048]);
    assert!(rbl_export::verify_databases(dest.path()).unwrap().errors.is_empty());
}

#[test]
fn a_stick_row_another_selected_track_names_is_not_taken_by_its_file() {
    let (src, dest) = (tempfile::tempdir().unwrap(), common::stick());
    let mut tracks = itunes_stick(src.path(), dest.path());
    let claimed = rows(dest.path()).into_iter().find(|t| t.master_content_id == FOREIGN[0]).unwrap();
    // A selected track whose id is the one that row carries, with other
    // audio: the row is that track's by its master ids, even though it holds
    // track 2's file.
    let other = tempfile::tempdir().unwrap();
    let mut owner = track(other.path(), 9);
    std::fs::write(&owner.source_path, vec![9_u8; 4096]).unwrap();
    owner.id = FOREIGN[0];
    tracks.push(owner);
    let playlists = set(&tracks);
    sync_to(dest.path(), &tracks, &playlists);
    let after = rows(dest.path());
    let row = after.iter().find(|t| t.id == claimed.id).unwrap();
    assert_eq!(row.master_content_id, FOREIGN[0], "the row stays the track's its master ids name");
    let two = after.iter().find(|t| t.master_content_id == 2).expect("track 2 is on the stick");
    assert_ne!(two.id, claimed.id, "track 2 did not take that row");
    assert_eq!(std::fs::read(dest.path().join(two.path.trim_start_matches('/'))).unwrap(), vec![2_u8; 2048]);
}

#[test]
fn one_stick_copy_goes_to_one_track() {
    let (src, dest) = (tempfile::tempdir().unwrap(), common::stick());
    let mut tracks = itunes_stick(src.path(), dest.path());
    // A second library entry for track 2's file.
    let mut twin = tracks[1].clone();
    twin.id = 4;
    twin.title = "Track 4".into();
    tracks.push(twin);
    let playlists = set(&tracks);
    let report = sync_to(dest.path(), &tracks, &playlists);
    assert_eq!(report.bytes_copied, 2048, "the twin is copied beside the adopted row");
    let after = rows(dest.path());
    assert_eq!(after.len(), 4);
    let masters: BTreeSet<u64> = after.iter().map(|t| t.master_content_id).collect();
    assert_eq!(masters, BTreeSet::from([1, 2, 3, 4]));
}

/// rekordbox shortens a long file name on the stick to 48 characters, the
/// stem cut and the extension kept [OBS: 191 rows of that stick, e.g.
/// `01 … (Defqon.1 Australia Anth.mp3` for `01 … (Defqon.1 Australia Anthem
/// 2015) (Pro Mix).mp3`, byte-identical]. The stick here gets that name by
/// exporting a copy of the source under it.
#[test]
fn a_stick_copy_under_rekordboxs_shortened_name_is_kept() {
    let (src, dest) = (tempfile::tempdir().unwrap(), common::stick());
    let long = "01 A Very Long Title For The Summer Festival Anthem 2015 (Pro Mix).mp3";
    let short = "01 A Very Long Title For The Summer Festival.mp3";
    assert_eq!(short.chars().count(), 48);
    let mut library = track(src.path(), 1);
    library.source_path = src.path().join(long);
    std::fs::write(&library.source_path, vec![5_u8; 4096]).unwrap();
    let stick_src = tempfile::tempdir().unwrap();
    let mut exported = library.clone();
    exported.id = FOREIGN[0];
    exported.source_path = stick_src.path().join(short);
    std::fs::copy(&library.source_path, &exported.source_path).unwrap();
    sync_to(dest.path(), std::slice::from_ref(&exported), &set(std::slice::from_ref(&exported)));
    std::fs::remove_file(rbl_export::Manifest::path(dest.path())).unwrap();
    for file in rbl_export::sync_record::FILES {
        std::fs::remove_file(dest.path().join(file)).unwrap();
    }
    let theirs = rows(dest.path()).remove(0);
    assert!(theirs.path.ends_with(short), "{}", theirs.path);
    let files = audio_files(dest.path());
    let tracks = [library];
    let playlists = set(&tracks);

    let plan = preview(dest.path(), &tracks, &playlists);
    assert_eq!((plan.estimate.copy_bytes, plan.estimate.tracks_kept), (0, 1), "{:?}", plan.estimate);
    let report = sync_to(dest.path(), &tracks, &playlists);
    assert_eq!(report.bytes_copied, 0, "the shortened copy is the track's");
    assert_eq!(audio_files(dest.path()), files);
    let after = rows(dest.path());
    assert_eq!(after.len(), 1);
    assert_eq!((after[0].id, after[0].master_content_id, after[0].path.as_str()), (theirs.id, 1, theirs.path.as_str()));

    // A shortened name with other bytes of the same size stays the stick's.
    let (src, dest) = (tempfile::tempdir().unwrap(), common::stick());
    let mut library = tracks[0].clone();
    library.source_path = src.path().join(long);
    std::fs::write(&library.source_path, vec![5_u8; 4096]).unwrap();
    let mut other = exported.clone();
    std::fs::write(&other.source_path, vec![6_u8; 4096]).unwrap();
    other.title = "Other".into();
    sync_to(dest.path(), std::slice::from_ref(&other), &set(std::slice::from_ref(&other)));
    std::fs::remove_file(rbl_export::Manifest::path(dest.path())).unwrap();
    let report = sync_to(dest.path(), std::slice::from_ref(&library), &set(std::slice::from_ref(&library)));
    assert_eq!(report.bytes_copied, 4096);
    assert_eq!(rows(dest.path()).len(), 2);
}

#[test]
fn another_librarys_rows_are_not_taken_by_their_files() {
    let (src, dest) = (tempfile::tempdir().unwrap(), common::stick());
    let tracks = itunes_stick(src.path(), dest.path());
    let playlists = set(&tracks);
    let report = rbl_export::export_full(dest.path(), &tracks, &playlists, &[], None, Some(&source(DB_ID + 1)), &mut |_| {}).unwrap();
    assert_eq!(report.bytes_copied, 3 * 2048, "another library's rows stay the stick's");
    assert_eq!(rows(dest.path()).len(), 6);
}
