use crate::engine::*;
use anyhow::Result;
use std::{fs, io::Write, sync::atomic::AtomicBool};
struct Sample {
    dir: tempfile::TempDir,
    db: rusqlite::Connection,
    stop: AtomicBool,
    device: Device,
}
impl Sample {
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        fs::create_dir(dir.path().join(META))?;
        let db = open(dir.path())?;
        Ok(Self {
            dir,
            db,
            stop: false.into(),
            device: Device {
                id: "iPhone-A".into(),
                name: "Test".into(),
            },
        })
    }
    fn job(&self) -> Job<'_> {
        Job {
            root: self.dir.path(),
            db: &self.db,
            stop: &self.stop,
            progress: &|_| {},
        }
    }
    fn backup(&self, src: &dyn Source) -> Result<Report> {
        self.job().backup(&self.device, src)
    }
    fn count(&self) -> i64 {
        self.db
            .query_row("SELECT count(*) FROM entries", [], |r| r.get(0))
            .unwrap()
    }
}
struct Media {
    key: &'static str,
    bytes: &'static [u8],
    length: u64,
    name: &'static str,
}
fn sample() -> Media {
    Media {
        key: "one",
        bytes: b"video",
        length: 5,
        name: "clip.MOV",
    }
}
impl Source for Media {
    fn list(&self) -> Result<Vec<Item>> {
        Ok(vec![Item {
            key: self.key.into(),
            name: self.name.into(),
            date: "2026-12-01".into(),
            size: self.length,
            revision: "revision 1".into(),
            ..Default::default()
        }])
    }
    fn copy(&self, _: &Item, out: &mut dyn Write) -> Result<()> {
        out.write_all(self.bytes)?;
        Ok(())
    }
}
#[test]
fn no_repeat_and_exact_repair() -> Result<()> {
    let t = Sample::new()?;
    assert_eq!(t.backup(&sample())?.added, 1);
    assert_eq!(t.backup(&sample())?.skipped, 1);
    let path = t.dir.path().join("2026/12/clip.MOV");
    fs::remove_file(&path)?;
    assert_eq!(t.job().verify()?.failed, 1);
    assert_eq!(t.backup(&sample())?.restored, 1);
    assert_eq!(fs::read(path)?, b"video");
    assert_eq!(t.count(), 1);
    Ok(())
}
#[test]
fn same_name_and_different_content_never_overwrite() -> Result<()> {
    let t = Sample::new()?;
    t.backup(&sample())?;
    let other = Media {
        key: "two",
        bytes: b"other",
        ..sample()
    };
    assert_eq!(t.backup(&other)?.added, 1);
    assert_eq!(t.backup(&other)?.skipped, 1);
    assert_eq!(fs::read(t.dir.path().join("2026/12/clip.MOV"))?, b"video");
    assert_eq!(fs::read(t.dir.path().join("2026/12/clip_1.MOV"))?, b"other");
    assert_eq!(t.job().verify()?.checked, 2);
    Ok(())
}
#[test]
fn missing_original_is_not_replaced_by_an_edit() -> Result<()> {
    let t = Sample::new()?;
    t.backup(&sample())?;
    let path = t.dir.path().join("2026/12/clip.MOV");
    fs::remove_file(&path)?;
    let r = t.backup(&Media {
        bytes: b"other",
        ..sample()
    })?;
    assert_eq!((r.failed, r.added, r.restored), (1, 1, 0));
    assert!(!path.exists());
    assert_eq!(t.job().verify()?.failed, 1);
    Ok(())
}
#[test]
fn truncation_and_overrun_are_rejected_then_retried() -> Result<()> {
    let t = Sample::new()?;
    for length in [4, 6] {
        assert_eq!(t.backup(&Media { length, ..sample() })?.failed, 1);
        assert_eq!(t.count(), 0);
        assert!(!t.dir.path().join("2026").exists());
    }
    assert_eq!(t.backup(&sample())?.added, 1);
    Ok(())
}
#[test]
fn folder_dates_unknown_sidecars_and_no_mirrored_delete() -> Result<()> {
    let t = Sample::new()?;
    let folder = tempfile::tempdir()?;
    let src = Folder(folder.path().canonicalize()?);
    for name in ["截图.png", "IMG_0023.AAE", "ignore.txt"] {
        fs::write(src.0.join(name), b"hello")?;
    }
    assert_eq!(t.backup(&src)?.added, 2);
    fs::remove_file(src.0.join("截图.png"))?;
    assert_eq!(t.backup(&src)?.skipped, 1);
    assert_eq!(fs::read(t.dir.path().join("Unknown/截图.png"))?, b"hello");
    assert_eq!(t.count(), 2);
    Ok(())
}
#[test]
fn detect_same_size_corruption_and_refuse_bad_export() -> Result<()> {
    let t = Sample::new()?;
    t.backup(&sample())?;
    let dest = tempfile::tempdir()?;
    export_file(t.dir.path(), &t.db, 1, dest.path())?;
    assert!(export_file(t.dir.path(), &t.db, 1, dest.path()).is_err());
    assert_eq!(fs::read(dest.path().join("clip.MOV"))?, b"video");
    fs::write(t.dir.path().join("2026/12/clip.MOV"), b"videx")?;
    assert_eq!(t.job().verify()?.failed, 1);
    assert!(export_file(t.dir.path(), &t.db, 1, tempfile::tempdir()?.path()).is_err());
    Ok(())
}
#[test]
fn path_escape_is_rejected() -> Result<()> {
    let t = Sample::new()?;
    for name in ["../out.jpg", "sub/a.jpg", "..\\a.jpg"] {
        assert_eq!(t.backup(&Media { name, ..sample() })?.failed, 1)
    }
    assert!(within(t.dir.path(), "../etc").is_err());
    assert_eq!(t.count(), 0);
    Ok(())
}
#[test]
fn first_import_does_not_start_if_space_insufficient() -> Result<()> {
    let t = Sample::new()?;
    assert!(t
        .backup(&Media {
            length: u64::MAX,
            ..sample()
        })
        .is_err());
    assert_eq!(t.count(), 0);
    Ok(())
}
#[test]
fn manual_pause_and_resume() -> Result<()> {
    let t = Sample::new()?;
    t.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(t.backup(&sample())?.stopped);
    assert_eq!(t.count(), 0);
    t.stop.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(t.backup(&sample())?.added, 1);
    Ok(())
}
#[test]
fn two_sources_do_not_collapse_identical_media() -> Result<()> {
    let t = Sample::new()?;
    t.backup(&sample())?;
    let second = Device {
        id: "iPhone-B".into(),
        name: "Test".into(),
    };
    let r = t.job().backup(&second, &sample())?;
    assert_eq!(r.added, 1);
    assert_eq!(t.count(), 2);
    Ok(())
}
