//! Forgetting untouched Local browse records: by command and when the library opens; changed,
//! recent and visible records stay; a crash replays it; browsing again brings records back.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::json;

use crate::{LibrarySource, Selection, Session};

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lc-forget-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn png(p: &Path, seed: u8) {
    let img = lightcraft_raster::Rgba8::from_fn(16, 12, |x, y| [(x * 9) as u8, (y * 11) as u8, seed, 255]);
    let b =
        crate::export::encode_image(&img, &crate::export::ExportOptions { format: crate::export::ExportFormat::Png, ..Default::default() }).unwrap();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b).unwrap();
}

fn open(lib: &Path, clock: &Arc<Mutex<String>>) -> Session {
    let mut s = Session::new().with_fs();
    let c = clock.clone();
    s.clock = Box::new(move || c.lock().unwrap().clone());
    s.open_library(lib, false).unwrap();
    s
}

fn set(clock: &Arc<Mutex<String>>, t: &str) {
    *clock.lock().unwrap() = t.to_string();
}

fn local_paths(s: &Session) -> Vec<String> {
    let mut v: Vec<String> = s
        .catalog
        .photos()
        .filter(|p| p.local)
        .filter_map(|p| match &p.source {
            lightcraft_catalog::Source::File { path } => Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// Leave the folder view (nothing browsed is visible or selected any more).
fn look_elsewhere(s: &mut Session) {
    s.execute("library.source", &json!({"kind": "all"})).unwrap();
    s.selection = Selection::default();
    s.previous_active = None;
    s.undo.clear();
}

#[test]
fn untouched_records_of_unbrowsed_folders_are_forgotten_and_come_back() {
    let root = temp_dir("cmd");
    let (a, b, lib) = (root.join("a"), root.join("b"), root.join("lib"));
    for (i, n) in ["a1.png", "a2.png", "a3.png"].iter().enumerate() {
        png(&a.join(n), i as u8);
    }
    png(&b.join("b1.png"), 7);
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    // the user rates a2 (a change: kept)
    let a2 = s.catalog.photos().find(|p| p.file_name == "a2.png").unwrap().id;
    s.selection = Selection::single(a2);
    s.execute("photo.rate", &json!({"rating": 3})).unwrap();
    set(&clock, "2026-08-25T10:00:00");
    s.execute("library.browse", &json!({"path": b.to_string_lossy()})).unwrap();
    look_elsewhere(&mut s);

    // 40 days after a was browsed, 16 after b
    set(&clock, "2026-09-10T10:00:00");
    let dry = s.execute("library.forgetLocal", &json!({"dryRun": true})).unwrap();
    assert_eq!(
        (dry["local"].as_u64(), dry["forgotten"].as_u64(), dry["keptTouched"].as_u64(), dry["keptRecent"].as_u64()),
        (Some(4), Some(2), Some(1), Some(1)),
        "{dry}"
    );
    assert_eq!(local_paths(&s).len(), 4, "a dry run changes nothing");
    let r = s.execute("library.forgetLocal", &json!({})).unwrap();
    assert_eq!(r["forgotten"], 2, "{r}");
    assert_eq!(local_paths(&s), vec!["a2.png", "b1.png"]);
    // files on disk are untouched
    assert!(["a1.png", "a2.png", "a3.png"].iter().all(|n| a.join(n).exists()));
    // not an undo step
    assert!(s.undo.is_empty());

    // a crash now: the log replays the same catalog
    let expect = s.catalog.to_snapshot();
    drop(s);
    let mut s = open(&lib, &clock);
    assert_eq!(s.library.as_ref().unwrap().report.failed, 0);
    assert_eq!(s.catalog.to_snapshot(), expect, "nothing more to forget on open, same state after replay");

    // browsing a again brings the forgotten files back, fresh; the rated one is the same record
    let r = s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    assert_eq!((r["photos"].as_u64(), r["new"].as_u64()), (Some(3), Some(2)), "{r}");
    assert_eq!(s.catalog.photo(a2).unwrap().rating, 3);
    // while a is shown, nothing in it goes, whatever the time
    set(&clock, "2027-09-10T10:00:00");
    assert_eq!(s.execute("library.forgetLocal", &json!({"dryRun": true})).unwrap()["forgotten"], 1, "only b1 (not visible)");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn opening_the_library_forgets_per_the_preference() {
    let root = temp_dir("open");
    let (a, lib) = (root.join("a"), root.join("lib"));
    png(&a.join("x.png"), 1);
    png(&a.join("y.png"), 2);
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    look_elsewhere(&mut s);
    // 0 = never
    let r = s.execute("library.preferences", &json!({"forgetLocalDays": 0})).unwrap();
    assert_eq!(r["forgetLocalDays"], 0);
    s.close_library().unwrap();
    drop(s);
    set(&clock, "2027-01-01T10:00:00");
    let mut s = open(&lib, &clock);
    assert_eq!(local_paths(&s).len(), 2, "never");
    assert!(s.library.as_ref().unwrap().forgot_local.is_none());
    // back to 30 days: the next open forgets them
    s.execute("library.preferences", &json!({"forgetLocalDays": 30})).unwrap();
    s.source = LibrarySource::All;
    s.close_library().unwrap();
    drop(s);
    let s = open(&lib, &clock);
    assert!(local_paths(&s).is_empty());
    let info = {
        let mut s = s;
        s.execute("library.info", &json!({})).unwrap()
    };
    assert_eq!(info["forgotLocal"]["forgotten"], 2, "{info}");
    assert!(a.join("x.png").exists() && a.join("y.png").exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// A file with an XMP sidecar comes in with the sidecar's rating and keywords: that is its
/// browse state, not a user change, so the record is forgotten like any other — and the sidecar
/// stays byte for byte, so browsing again reads the same values back.
#[test]
fn sidecar_values_are_not_user_changes_and_sidecars_stay() {
    let root = temp_dir("xmp");
    let (a, lib) = (root.join("a"), root.join("lib"));
    png(&a.join("x.png"), 1);
    let x = a.join("x.png").to_string_lossy().to_string();
    let mut p = lightcraft_catalog::Photo::new(
        lightcraft_catalog::PhotoId(1),
        lightcraft_catalog::Source::File { path: x.clone() },
        "x.png",
        "PNG",
        16,
        12,
        "2026-01-01T00:00:00",
    );
    p.rating = 4;
    p.meta.keywords = vec!["dunes".into()];
    let side = crate::sidecar::sidecar_path(&x, Default::default());
    std::fs::write(&side, crate::sidecar::sidecar_packet(&p, &lightcraft_catalog::Catalog::new())).unwrap();
    let packet = std::fs::read(&side).unwrap();

    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    let rec = s.catalog.photos().find(|p| p.local).unwrap().clone();
    assert_eq!((rec.rating, rec.meta.keywords.clone()), (4, vec!["dunes".to_string()]), "read from the sidecar");
    look_elsewhere(&mut s);
    set(&clock, "2026-10-01T10:00:00");
    assert_eq!(s.execute("library.forgetLocal", &json!({})).unwrap()["forgotten"], 1);
    assert_eq!(std::fs::read(&side).unwrap(), packet, "the sidecar is untouched");
    s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    let back = s.catalog.photos().find(|p| p.local).unwrap();
    assert_ne!(back.id, rec.id, "a fresh record");
    assert_eq!((back.rating, back.meta.keywords.clone()), (4, vec!["dunes".to_string()]));
    let _ = std::fs::remove_dir_all(&root);
}

/// A catalog written before browse times existed: its Local records are kept on the first open
/// (their folders are stamped then), and forgotten only once the period has passed since.
#[test]
fn upgraded_catalogs_forget_nothing_at_first() {
    let root = temp_dir("upgrade");
    let (a, lib) = (root.join("a"), root.join("lib"));
    png(&a.join("x.png"), 1);
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    look_elsewhere(&mut s);
    s.close_library().unwrap();
    drop(s);
    // strip the times and baselines, as an older version would have written the snapshot
    let snap = std::fs::read_to_string(lib.join("catalog.snap")).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&snap).unwrap();
    v["catalog"].as_object_mut().unwrap().remove("browsed");
    for p in v["catalog"]["photos"].as_object_mut().unwrap().values_mut() {
        p.as_object_mut().unwrap().remove("local_baseline");
    }
    std::fs::write(lib.join("catalog.snap"), serde_json::to_vec(&v).unwrap()).unwrap();
    set(&clock, "2027-01-01T10:00:00");
    let s = open(&lib, &clock);
    assert_eq!(local_paths(&s).len(), 1, "kept on the first open after the upgrade");
    assert_eq!(s.catalog.last_browsed(&a.to_string_lossy()), Some("2027-01-01T10:00:00"));
    drop(s);
    set(&clock, "2027-02-15T10:00:00");
    let s = open(&lib, &clock);
    assert!(local_paths(&s).is_empty(), "the untouched legacy record goes once 30 days passed");
    let _ = std::fs::remove_dir_all(&root);
}

/// Issue #1392: files deleted by another app after their folder was browsed in Local stayed in
/// it, failing to load (and logging an error) on every visit. Browsing the folder again forgets
/// the untouched records of files that are gone; a rated one stays (shown as missing), so does a
/// photo added to the library, and nothing on disk is touched.
#[test]
fn browsing_again_forgets_untouched_records_of_deleted_files() {
    let root = temp_dir("gone");
    let (a, lib) = (root.join("a"), root.join("lib"));
    for (i, n) in ["a1.png", "a2.png", "a3.png", "a4.png"].iter().enumerate() {
        png(&a.join(n), i as u8);
    }
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    let r = s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    assert_eq!((r["new"].as_u64(), r["forgotten"].as_u64()), (Some(4), Some(0)), "{r}");
    let id = |s: &Session, n: &str| s.catalog.photos().find(|p| p.file_name == n).unwrap().id;
    let (a2, a4) = (id(&s, "a2.png"), id(&s, "a4.png"));
    s.selection = Selection::single(a2);
    s.execute("photo.rate", &json!({"rating": 3})).unwrap();
    s.execute("photo.addToLibrary", &json!({"ids": [a4.0]})).unwrap();
    look_elsewhere(&mut s);
    for n in ["a1.png", "a2.png", "a4.png"] {
        std::fs::remove_file(a.join(n)).unwrap();
    }

    let r = s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    assert_eq!((r["new"].as_u64(), r["forgotten"].as_u64(), r["photos"].as_u64()), (Some(0), Some(1), Some(3)), "{r}");
    assert_eq!(local_paths(&s), vec!["a2.png", "a3.png"], "the untouched record of a1 is forgotten, the rated a2 stays");
    assert!(s.catalog.photo(a4).is_some_and(|p| !p.local), "a library photo of a deleted file stays");
    assert!(a.join("a3.png").exists());
    assert!(s.undo.is_empty(), "not an undo step");
    // browsing once more changes nothing
    let r = s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    assert_eq!(r["forgotten"], 0, "{r}");

    // journaled: the library opens in the same state
    let expect = s.catalog.to_snapshot();
    drop(s);
    let s = open(&lib, &clock);
    assert_eq!(s.catalog.to_snapshot(), expect);
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn incomplete_browses_report_unreadable_links_and_keep_local_records() {
    let root = temp_dir("incomplete-browse");
    let photos = root.join("photos");
    let link = photos.join("linked.png");
    let gone = photos.join("gone.png");
    let target = root.join("target.png");
    png(&target, 1);
    png(&gone, 2);
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&root.join("lib"), &clock);
    let r = s.execute("library.browse", &json!({"path": photos})).unwrap();
    assert_eq!(r["new"], 2, "{r}");

    std::fs::remove_file(&gone).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("linked.png", &link).unwrap();
    png(&photos.join("new.png"), 3);
    for subfolders in [false, true] {
        look_elsewhere(&mut s);
        let r = s.execute("library.browse", &json!({"path": photos, "subfolders": subfolders})).unwrap();
        assert_eq!(r["skipped"]["inaccessible"], 1, "{r}");
        assert_eq!(r["forgotten"], 0, "{r}");
        assert_eq!(local_paths(&s), ["gone.png", "linked.png", "new.png"]);
    }

    look_elsewhere(&mut s);
    std::fs::remove_file(&link).unwrap();
    let r = s.execute("library.browse", &json!({"path": photos})).unwrap();
    assert_eq!(r["forgotten"], 2, "{r}");
    assert_eq!(local_paths(&s), ["new.png"]);
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

/// Opens `lib` with a probe that counts the originals it checks.
fn open_counting(lib: &Path, clock: &Arc<Mutex<String>>) -> (Session, Arc<std::sync::atomic::AtomicUsize>) {
    let checks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut s = Session::new().with_fs();
    let c = clock.clone();
    s.clock = Box::new(move || c.lock().unwrap().clone());
    let n = checks.clone();
    s.media.availability.set_probe(Arc::new(move |p| {
        n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Path::new(p).exists()
    }));
    s.open_library(lib, false).unwrap();
    (s, checks)
}

/// A library last shown on Missing Photos opens without checking its originals: that view holds
/// no Local records, so forgetting them needn't work it out, and no photo is picked from it (each
/// check can wait for a sleeping NAS; a big library on one froze the window for minutes).
#[test]
fn opening_on_missing_photos_checks_no_originals() {
    let root = temp_dir("missing");
    let (a, lib) = (root.join("a"), root.join("lib"));
    for i in 0..5 {
        png(&a.join(format!("m{i}.png")), i);
    }
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    s.execute("library.import", &json!({"paths": [a.to_string_lossy()], "mode": "add"})).unwrap();
    s.execute("library.source", &json!({"kind": "missing"})).unwrap();
    // every original is there: the view is empty and nothing is selected
    assert!(s.visible().is_empty());
    assert!(s.selection.active.is_none());
    s.close_library().unwrap();
    drop(s);
    let (s, checks) = open_counting(&lib, &clock);
    assert_eq!(s.source, LibrarySource::Missing, "the view is restored");
    assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 0, "opening an empty Missing view checked originals");
    assert!(s.library.as_ref().unwrap().forgot_local.is_some(), "forgetting still ran");
    drop(s);

    // the originals go: the view lists them, one is active
    std::fs::remove_dir_all(&a).unwrap();
    let mut s = open(&lib, &clock);
    s.execute("library.source", &json!({"kind": "all"})).unwrap();
    s.execute("library.source", &json!({"kind": "missing"})).unwrap();
    assert_eq!(s.visible().len(), 5, "all five are missing");
    assert!(s.selection.active.is_some());
    s.close_library().unwrap();
    drop(s);
    let (s, checks) = open_counting(&lib, &clock);
    assert_eq!(s.source, LibrarySource::Missing);
    assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 0, "opening a full Missing view checked originals");
    let _ = std::fs::remove_dir_all(&root);
}

/// A file browsed in Local that a library photo was relinked to (Find Missing Photos did this
/// before the Local record gave way) showed twice: opening the library, or `library.forgetLocal`
/// whatever its days, forgets the untouched Local record. One rated there stays.
#[test]
fn local_records_of_library_photos_files_are_forgotten() {
    use lightcraft_catalog::{Op, Source};
    let root = temp_dir("doubled");
    let (old, new, lib) = (root.join("old"), root.join("new"), root.join("lib"));
    png(&old.join("a.png"), 1);
    png(&old.join("b.png"), 2);
    png(&old.join("d.png"), 4);
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    s.execute("library.import", &json!({"paths": [old.to_string_lossy()]})).unwrap();
    // the files browsed at their new place while the old ones were still there (so browsing relinks nothing)
    std::fs::create_dir_all(&new).unwrap();
    for name in ["a.png", "b.png", "d.png"] {
        std::fs::copy(old.join(name), new.join(name)).unwrap();
    }
    // a file only browsed there, which the library doesn't have: its record is not doubled
    png(&new.join("c.png"), 3);
    s.execute("library.browse", &json!({"path": new.to_string_lossy()})).unwrap();
    std::fs::remove_dir_all(&old).unwrap();
    let rated = s.catalog.photos().find(|p| p.local && p.file_name == "b.png").unwrap().id;
    s.selection = Selection::single(rated);
    s.execute("photo.rate", &json!({"rating": 3})).unwrap();
    // a record holding a smart preview (the library photo may not find it under its own key)
    let previewed = s.catalog.photos().find(|p| p.local && p.file_name == "d.png").unwrap().clone();
    let smart = crate::smart::file_path(&s.media.smart_dir.clone().unwrap(), &previewed);
    std::fs::create_dir_all(smart.parent().unwrap()).unwrap();
    std::fs::write(&smart, b"preview").unwrap();
    // the state the old Find Missing Photos left
    let library: Vec<(lightcraft_catalog::PhotoId, String)> =
        s.catalog.photos().filter(|p| p.in_library()).map(|p| (p.id, p.file_name.clone())).collect();
    let ops = library
        .iter()
        .map(|(id, name)| Op::Relink {
            id: *id,
            file_name: name.clone(),
            source: Source::File { path: new.join(name).to_string_lossy().to_string() },
            format: None,
            kind: None,
        })
        .collect();
    s.commit("setup", Op::Batch { ops }).unwrap();
    look_elsewhere(&mut s);
    // (the preference is never: doubled records go anyway)
    s.execute("library.preferences", &json!({"forgetLocalDays": 0})).unwrap();
    assert_eq!(s.execute("library.forgetLocal", &json!({"dryRun": true})).unwrap()["doubled"], 1);
    assert_eq!(local_paths(&s), ["a.png", "b.png", "c.png", "d.png"], "a dry run changes nothing");
    s.close_library().unwrap();
    drop(s);
    let s = open(&lib, &clock);
    assert_eq!(
        local_paths(&s),
        ["b.png", "c.png", "d.png"],
        "the rated record stays, so do the one with a smart preview and one the library has no file of"
    );
    assert_eq!(s.catalog.photos().filter(|p| p.in_library()).count(), 3, "the library's photos stay");
    assert!(new.join("a.png").exists(), "no file is touched");
    let _ = std::fs::remove_dir_all(&root);
}

/// A Local photo moves to another folder like a library one and stays Local; moving it isn't an edit, so
/// its record still goes once the folder it went to is no longer browsed.
#[test]
fn a_local_photo_moves_stays_local_and_is_still_forgotten() {
    let root = temp_dir("move");
    let (from, to) = (root.join("from"), root.join("to"));
    png(&from.join("a.png"), 1);
    png(&from.join("b.png"), 2);
    std::fs::create_dir_all(&to).unwrap();
    let clock = Arc::new(Mutex::new("2026-10-01T10:00:00".to_string()));
    let mut s = open(&root.join("lib"), &clock);
    s.execute("library.browse", &json!({"path": from.to_string_lossy()})).unwrap();
    let ids: Vec<u64> = s.catalog.photos().map(|p| p.id.0).collect();
    s.execute("photo.rate", &json!({"ids": [ids[1]], "rating": 4})).unwrap();
    let r = s.execute("photo.moveToFolder", &json!({"ids": ids, "folder": to.to_string_lossy()})).unwrap();
    assert_eq!(r["moved"], 2);
    assert!(to.join("a.png").is_file() && to.join("b.png").is_file() && !from.join("a.png").exists());
    assert_eq!(local_paths(&s).len(), 2, "moving doesn't add them to the library");

    s.execute("edit.undo", &json!({})).unwrap();
    assert!(from.join("a.png").is_file() && !to.join("a.png").exists(), "undo moves them back");
    s.execute("edit.redo", &json!({})).unwrap();

    // the folder they went to shows those records, not new ones
    let r = s.execute("library.browse", &json!({"path": to.to_string_lossy()})).unwrap();
    assert_eq!((r["photos"].as_u64(), r["new"].as_u64()), (Some(2), Some(0)), "{r}");
    look_elsewhere(&mut s);
    set(&clock, "2026-12-01T10:00:00");
    s.execute("library.forgetLocal", &json!({"days": 30})).unwrap();
    let left: Vec<u64> = s.catalog.photos().map(|p| p.id.0).collect();
    assert_eq!(left, [ids[1]], "only the rated one is kept");
    let _ = std::fs::remove_dir_all(&root);
}

/// A library photo whose file another app moved to a folder that was then browsed, rated `rating` stars there. Returns
/// the session, the library's photo, the Local one, and the two folders.
fn moved_out(root: &Path, rating: u8) -> (Session, u64, u64, PathBuf, PathBuf) {
    let (home, away) = (root.join("home"), root.join("away"));
    png(&home.join("a.png"), 1);
    std::fs::create_dir_all(&away).unwrap();
    let mut s = open(&root.join("lib"), &Arc::new(Mutex::new("2026-10-01T10:00:00".to_string())));
    s.execute("library.import", &json!({"paths": [home.to_string_lossy()], "mode": "add"})).unwrap();
    let original = s.catalog.photos().next().unwrap().id.0;
    s.execute("photo.rate", &json!({"ids": [original], "rating": 4})).unwrap();
    std::fs::write(home.join("a.xmp"), "left behind").unwrap();
    std::fs::rename(home.join("a.png"), away.join("a.png")).unwrap();
    s.execute("library.browse", &json!({"path": away.to_string_lossy()})).unwrap();
    let local = s.catalog.photos().find(|p| p.local).unwrap().id.0;
    if rating > 0 {
        s.execute("photo.rate", &json!({"ids": [local], "rating": rating})).unwrap();
    }
    (s, original, local, home, away)
}

/// A photo another app moved away and LightCraft moves back is the library's photo again, not a second one.
#[test]
fn a_local_photo_moved_back_to_its_missing_original_gives_way_to_it() {
    let root = temp_dir("move-home");
    let (mut s, original, local, home, away) = moved_out(&root, 0);
    let ids = |s: &Session| {
        let mut v: Vec<u64> = s.catalog.photos().map(|p| p.id.0).collect();
        v.sort_unstable();
        v
    };
    let before = s.catalog.to_snapshot();
    let to = home.to_string_lossy().to_string();
    assert!(s.local_joining(&[lightcraft_catalog::PhotoId(local)], &to).is_empty(), "the question doesn't count it as added");
    let r = s.execute("photo.moveToFolder", &json!({"ids": [local], "folder": to})).unwrap();
    assert_eq!((r["moved"].as_u64(), r["added"].as_u64(), r["local"].as_u64()), (Some(1), Some(0), Some(0)), "{r}");
    assert_eq!(ids(&s), [original]);
    assert_eq!(s.catalog.photo(lightcraft_catalog::PhotoId(original)).unwrap().rating, 4);
    assert!(home.join("a.png").is_file() && !away.join("a.png").exists());
    assert!(s.selection.ids.iter().all(|id| id.0 != local), "the record that went isn't selected");
    assert!(crate::cmd::missing::missing(&s).is_empty());

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.catalog.to_snapshot(), before, "both records are back");
    assert!(away.join("a.png").is_file() && !home.join("a.png").exists());
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(ids(&s), [original]);
    assert!(home.join("a.png").is_file());
    assert_eq!(std::fs::read_to_string(home.join("a.xmp")).unwrap(), "left behind", "the original's sidecar is not replaced");
    let _ = std::fs::remove_dir_all(&root);
}

/// Nothing of the person's is dropped, and no other photo takes the missing one's place: not one whose file was
/// replaced since it was browsed either.
#[test]
fn a_local_photo_that_cannot_give_way_to_a_missing_original_is_refused() {
    for (case, rating, replaced, why) in [("rated", 2, false, "was rated, edited"), ("replaced", 0, true, "belongs to a photo whose file is missing")]
    {
        let root = temp_dir(&format!("move-home-{case}"));
        let (mut s, _, local, home, away) = moved_out(&root, rating);
        if replaced {
            png(&away.join("a.png"), 2);
        }
        let before = s.catalog.to_snapshot();
        let e = s.execute("photo.moveToFolder", &json!({"ids": [local], "folder": home.to_string_lossy()})).unwrap_err().to_string();
        assert!(e.contains(why) && e.contains("nothing was moved"), "{case}: {e}");
        assert_eq!(s.catalog.to_snapshot(), before, "{case}");
        assert!(away.join("a.png").is_file() && !home.join("a.png").exists(), "{case}");
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// `addToLibrary` adds the Local photos with the move, as one undo step; those already in the folder join too.
#[test]
fn a_move_can_add_local_photos_to_the_library_in_one_step() {
    let root = temp_dir("move-add");
    let (from, to) = (root.join("from"), root.join("to"));
    png(&from.join("a.png"), 1);
    std::fs::create_dir_all(&to).unwrap();
    let clock = Arc::new(Mutex::new("2026-10-01T10:00:00".to_string()));
    let mut s = open(&root.join("lib"), &clock);
    s.execute("library.browse", &json!({"path": from.to_string_lossy()})).unwrap();
    let ids: Vec<u64> = s.catalog.photos().map(|p| p.id.0).collect();
    let go = json!({"ids": ids, "folder": to.to_string_lossy(), "addToLibrary": true});
    let r = s.execute("photo.moveToFolder", &go).unwrap();
    assert_eq!((r["moved"].as_u64(), r["added"].as_u64(), r["local"].as_u64()), (Some(1), Some(1), Some(0)), "{r}");
    assert!(to.join("a.png").is_file() && local_paths(&s).is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(from.join("a.png").is_file());
    assert_eq!(local_paths(&s), ["a.png"], "one undo takes both back");

    let r = s.execute("photo.moveToFolder", &json!({"ids": ids, "folder": from.to_string_lossy(), "addToLibrary": true})).unwrap();
    assert_eq!((r["moved"].as_u64(), r["added"].as_u64()), (Some(0), Some(1)), "already there: only added");
    assert!(local_paths(&s).is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

/// Unless told otherwise, Local photos join the library when the folder they go to is listed in Folders after
/// the move: it holds library photos, in itself or a folder inside it, or library photos move there with them.
#[test]
fn local_photos_join_the_library_in_a_folder_that_folders_lists() {
    let root = temp_dir("move-listed");
    let (from, trips) = (root.join("from"), root.join("trips"));
    for (i, n) in ["a.png", "b.png", "c.png", "d.png"].iter().enumerate() {
        png(&from.join(n), i as u8);
    }
    png(&trips.join("porto").join("p.png"), 9);
    let (loose, mixed) = (root.join("loose"), root.join("mixed"));
    std::fs::create_dir_all(&loose).unwrap();
    std::fs::create_dir_all(&mixed).unwrap();
    let clock = Arc::new(Mutex::new("2026-10-01T10:00:00".to_string()));
    let mut s = open(&root.join("lib"), &clock);
    for dir in [&trips.join("porto"), &from] {
        s.execute("library.browse", &json!({"path": dir.to_string_lossy()})).unwrap();
    }
    let id = |s: &Session, n: &str| s.catalog.photos().find(|p| p.file_name == n).unwrap().id.0;
    let (a, b, c, d, porto) = (id(&s, "a.png"), id(&s, "b.png"), id(&s, "c.png"), id(&s, "d.png"), id(&s, "p.png"));
    s.execute("photo.addToLibrary", &json!({"ids": [porto, c]})).unwrap();
    let mut go = |ids: &[u64], to: &Path, add: Option<bool>| {
        let mut p = json!({"ids": ids, "folder": to.to_string_lossy()});
        if let Some(add) = add {
            p["addToLibrary"] = json!(add);
        }
        let r = s.execute("photo.moveToFolder", &p).unwrap();
        (r["added"].as_u64().unwrap(), r["local"].as_u64().unwrap())
    };
    assert_eq!(go(&[a], &loose, None), (0, 1), "a folder Folders doesn't list");
    assert_eq!(go(&[a], &trips, Some(false)), (0, 1), "told to stay Local");
    assert_eq!(go(&[b], &trips, None), (1, 0), "listed for the folder inside it");
    assert_eq!(go(&[c, d], &mixed, None), (1, 0), "listed once the library photo is there");
    let _ = std::fs::remove_dir_all(&root);
}

/// Records of files gone from a folder are forgotten in the session that browsed them, though the browse's own undo
/// step added them and they are selected. Undo and redo go on without them.
#[test]
fn the_browse_that_added_a_record_does_not_keep_it_and_undo_goes_on() {
    let root = temp_dir("gone-undo");
    let (a, b, lib) = (root.join("a"), root.join("b"), root.join("lib"));
    for (i, n) in ["a1.png", "a2.png", "a3.png"].iter().enumerate() {
        png(&a.join(n), i as u8);
    }
    png(&b.join("b1.png"), 9);
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    let browse = |s: &mut Session, d: &Path| s.execute("library.browse", &json!({"path": d.to_string_lossy()})).unwrap();
    let id = |s: &Session, n: &str| s.catalog.photos().find(|p| p.file_name == n).unwrap().id;
    browse(&mut s, &a);
    let a3 = id(&s, "a3.png");
    s.execute("photo.rate", &json!({"ids": [a3.0], "rating": 3})).unwrap();
    browse(&mut s, &b);
    assert_eq!(s.undo.len(), 3, "a browsed, a3 rated, b browsed");

    // b's only photo goes: so does the step that would do nothing but take it out
    std::fs::remove_file(b.join("b1.png")).unwrap();
    assert_eq!(browse(&mut s, &b)["forgotten"], 1);
    assert_eq!(s.undo.len(), 2);
    // a1, selected, goes from a; its neighbour is selected
    browse(&mut s, &a);
    let a1 = id(&s, "a1.png");
    s.execute("library.select", &json!({"ids": [a1.0]})).unwrap();
    std::fs::remove_file(a.join("a1.png")).unwrap();
    assert_eq!(browse(&mut s, &a)["forgotten"], 1);
    assert_eq!(local_paths(&s), ["a2.png", "a3.png"]);
    assert_eq!(s.selection, Selection::single(id(&s, "a2.png")));

    // the steps left are undone and redone in turn
    let both = s.catalog.to_snapshot();
    s.undo_step().unwrap();
    assert_eq!(s.catalog.photo(a3).unwrap().rating, 0);
    s.undo_step().unwrap();
    assert!(local_paths(&s).is_empty(), "undoing the browse takes out the photos that are left");
    assert!(s.undo.is_empty());
    s.redo_step().unwrap();
    s.redo_step().unwrap();
    assert!(s.redo.is_empty());
    assert_eq!(local_paths(&s), ["a2.png", "a3.png"]);
    assert_eq!(s.catalog.photo(a3).unwrap().rating, 3);
    assert_eq!(s.catalog.to_snapshot().len(), both.len());
    let _ = std::fs::remove_dir_all(&root);
}

/// What keeps the record of a file that is gone: an edit, also one taken back that redo could bring again, a place
/// in an undo step that changed it, and a smart preview.
#[test]
fn records_of_gone_files_that_hold_something_stay() {
    let root = temp_dir("gone-kept");
    let (a, lib) = (root.join("a"), root.join("lib"));
    for (i, n) in ["plain.png", "rated.png", "redo.png", "smart.png", "unrated.png"].iter().enumerate() {
        png(&a.join(n), i as u8);
    }
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    let browse = |s: &mut Session| s.execute("library.browse", &json!({"path": a.to_string_lossy()})).unwrap();
    browse(&mut s);
    let id = |s: &Session, n: &str| s.catalog.photos().find(|p| p.file_name == n).unwrap().id;
    let rate = |s: &mut Session, n: &str, rating: u8| {
        let photo = id(s, n);
        s.execute("photo.rate", &json!({"ids": [photo.0], "rating": rating})).unwrap();
    };
    rate(&mut s, "rated.png", 2);
    rate(&mut s, "unrated.png", 2);
    rate(&mut s, "unrated.png", 0);
    rate(&mut s, "redo.png", 4);
    s.undo_step().unwrap();
    let previewed = s.catalog.photo(id(&s, "smart.png")).unwrap().clone();
    let smart = crate::smart::file_path(&s.media.smart_dir.clone().unwrap(), &previewed);
    std::fs::create_dir_all(smart.parent().unwrap()).unwrap();
    std::fs::write(&smart, b"preview").unwrap();
    std::fs::remove_dir_all(&a).unwrap();
    std::fs::create_dir_all(&a).unwrap();

    assert_eq!(browse(&mut s)["forgotten"], 1);
    assert_eq!(local_paths(&s), ["rated.png", "redo.png", "smart.png", "unrated.png"]);
    s.redo_step().unwrap();
    assert_eq!(s.catalog.photo(id(&s, "redo.png")).unwrap().rating, 4);
    let _ = std::fs::remove_dir_all(&root);
}

/// A disk that isn't there looks like a folder whose files are all gone: its records stay.
#[test]
fn records_on_a_disk_that_is_away_stay() {
    use lightcraft_catalog::{Op, Photo, PhotoId, Source};
    let disk = format!("/Volumes/lc-not-there-{}", std::process::id());
    let here = std::env::temp_dir().join("lc-not-there").to_string_lossy().to_string();
    let mut s = Session::new().with_fs();
    for (i, dir) in [&disk, &here].iter().enumerate() {
        let source = Source::File { path: format!("{dir}/x.png") };
        let mut p = Photo::new(PhotoId(i as u64 + 1), source, "x.png", "PNG", 16, 12, "2026-01-01T00:00:00");
        p.local = true;
        p.set_local_baseline();
        s.catalog.apply(Op::AddPhoto { photo: Box::new(p) }).unwrap();
    }
    assert_eq!(s.forget_gone_from(&here, false, &[], &[]), 1, "a folder on a disk that is there");
    assert_eq!(s.forget_gone_from(&disk, false, &[], &[]), 0, "a disk that is away");
    assert!(s.catalog.photo(PhotoId(1)).is_some());
}

/// Files in a subfolder that can't be read are not taken for gone; once it can be read, those that are gone go.
#[cfg(unix)]
#[test]
fn records_in_a_folder_without_access_stay() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_dir("no-access");
    let (a, lib) = (root.join("a"), root.join("lib"));
    let sub = a.join("sub");
    png(&a.join("top.png"), 1);
    png(&sub.join("gone.png"), 2);
    png(&sub.join("there.png"), 3);
    let clock = Arc::new(Mutex::new("2026-08-01T10:00:00".to_string()));
    let mut s = open(&lib, &clock);
    let browse = |s: &mut Session| s.execute("library.browse", &json!({"path": a.to_string_lossy(), "subfolders": true})).unwrap();
    browse(&mut s);
    std::fs::remove_file(sub.join("gone.png")).unwrap();
    let access = |mode: u32| std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(mode)).unwrap();
    access(0o000);
    if std::fs::read_dir(&sub).is_ok() {
        access(0o755);
        let _ = std::fs::remove_dir_all(&root);
        lightcraft_testkit::skip!(System, "a folder without access can still be read here (running as root?)");
        return;
    }
    let closed = browse(&mut s)["forgotten"].clone();
    access(0o755);
    assert_eq!(closed, 0, "nobody can tell whether they are gone");
    assert_eq!(local_paths(&s), ["gone.png", "there.png", "top.png"]);
    assert_eq!(browse(&mut s)["forgotten"], 1);
    assert_eq!(local_paths(&s), ["there.png", "top.png"]);
    let _ = std::fs::remove_dir_all(&root);
}

/// `folder` as a path from the working folder is the folder it names: the photos are recorded there in full and join.
#[test]
fn a_move_to_a_relative_folder_records_the_photo_in_full() {
    let root = temp_dir("move-relative");
    let (from, to) = (root.join("from"), root.join("to"));
    png(&from.join("a.png"), 1);
    png(&to.join("b.png"), 2);
    let cwd = std::env::current_dir().unwrap();
    // (no path leads from one drive to another)
    let Ok(rest) = to.strip_prefix(cwd.ancestors().last().unwrap()) else { return };
    let up: PathBuf = cwd.ancestors().skip(1).map(|_| "..").collect();
    let mut s = open(&root.join("lib"), &Arc::new(Mutex::new("2026-10-01T10:00:00".to_string())));
    s.execute("library.import", &json!({"paths": [to.to_string_lossy()], "mode": "add"})).unwrap();
    s.execute("library.browse", &json!({"path": from.to_string_lossy()})).unwrap();
    let a = s.catalog.photos().find(|p| p.local).unwrap().id;
    let r = s.execute("photo.moveToFolder", &json!({"ids": [a.0], "folder": up.join(rest).to_string_lossy()})).unwrap();
    assert_eq!((r["moved"].as_u64(), r["added"].as_u64()), (Some(1), Some(1)), "{r}");
    let path = to.join("a.png").to_string_lossy().to_string();
    assert_eq!(s.catalog.photo(a).unwrap().source, lightcraft_catalog::Source::File { path });
    let _ = std::fs::remove_dir_all(&root);
}

/// A library photo sharing the file of a Local one moves with it, so the destination is listed and the Local one
/// joins too. A photo named twice counts once.
#[test]
fn a_local_photo_joins_the_library_with_the_library_copy_of_its_file() {
    let root = temp_dir("move-copy");
    let (from, to) = (root.join("from"), root.join("to"));
    png(&from.join("a.png"), 1);
    std::fs::create_dir_all(&to).unwrap();
    let clock = Arc::new(Mutex::new("2026-10-01T10:00:00".to_string()));
    let mut s = open(&root.join("lib"), &clock);
    s.execute("library.browse", &json!({"path": from.to_string_lossy()})).unwrap();
    let master = s.catalog.photos().next().unwrap().id;
    s.execute("photo.virtualCopy", &json!({"ids": [master.0]})).unwrap();
    let copy = s.catalog.photos().find(|p| p.id != master).unwrap().id;
    if s.catalog.photo(copy).unwrap().local {
        s.execute("photo.addToLibrary", &json!({"ids": [copy.0]})).unwrap();
    }
    assert!(s.catalog.photo(master).unwrap().local && s.catalog.photo(copy).unwrap().in_library());
    let r = s.execute("photo.moveToFolder", &json!({"ids": [master.0, master.0], "folder": to.to_string_lossy()})).unwrap();
    assert_eq!((r["moved"].as_u64(), r["added"].as_u64(), r["local"].as_u64()), (Some(1), Some(1), Some(0)), "{r}");
    assert!(s.catalog.photo(master).unwrap().in_library());
    let _ = std::fs::remove_dir_all(&root);
}
