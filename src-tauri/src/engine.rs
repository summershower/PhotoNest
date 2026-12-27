use anyhow::{ensure, Context, Result};
use chrono::{Local, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tempfile::NamedTempFile;

pub const META: &str = ".photonest";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(default)]
pub struct Item {
    pub key: String,
    pub handle: String,
    pub name: String,
    pub size: u64,
    pub date: String,
    pub revision: String,
    pub group: String,
}
pub trait Source {
    fn list(&self) -> Result<Vec<Item>>;
    fn copy(&self, item: &Item, out: &mut dyn Write) -> Result<()>;
}
pub struct Folder(pub PathBuf);
impl Source for Folder {
    fn list(&self) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for file in walkdir::WalkDir::new(&self.0).sort_by_file_name() {
            let file = file?;
            if !file.file_type().is_file() {
                continue;
            }
            let name = file.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || kind(&name).is_none() {
                continue;
            }
            let key = file
                .path()
                .strip_prefix(&self.0)?
                .to_str()
                .context("文件路径编码不支持")?
                .to_owned();
            let info = file.metadata()?;
            items.push(Item {
                handle: key.clone(),
                key,
                name,
                size: info.len(),
                revision: format!("{:?}", info.modified()?),
                ..Default::default()
            });
        }
        Ok(items)
    }
    fn copy(&self, item: &Item, out: &mut dyn Write) -> Result<()> {
        let path = self.0.join(&item.handle);
        ensure!(path.canonicalize()?.starts_with(&self.0), "来源路径已改变");
        io::copy(&mut File::open(path)?, out)?;
        Ok(())
    }
}
pub fn kind(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "mov" | "mp4" | "m4v" | "avi" | "3gp" | "mpg" | "webm" => Some("video"),
        "aae" | "xmp" | "thm" => Some("sidecar"),
        "jpg" | "jpeg" | "heic" | "heif" | "png" | "tif" | "tiff" | "webp" | "bmp" | "dng"
        | "gif" | "avif" | "raw" => Some("photo"),
        _ => None,
    }
}
pub fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn file_hash(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    io::copy(&mut File::open(path)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
pub fn open(root: &Path) -> Result<Connection> {
    let dir = root.join(META);
    ensure!(
        dir.is_dir() && !dir.is_symlink(),
        "照片库不可用，请检查磁盘和目录"
    );
    let db = dir.join("library.sqlite");
    ensure!(!db.is_symlink(), "索引文件不能是链接");
    let c = Connection::open(db)?;
    c.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;
      CREATE TABLE IF NOT EXISTS entries (
        id INTEGER PRIMARY KEY, device TEXT, label TEXT, source TEXT, revision TEXT, original TEXT,
        path TEXT UNIQUE, bytes INTEGER, hash TEXT, taken TEXT, info TEXT, added TEXT, group_id TEXT);
      CREATE INDEX IF NOT EXISTS source_idx ON entries(device,source,revision);
      CREATE TABLE IF NOT EXISTS runs(id INTEGER PRIMARY KEY, started TEXT, label TEXT, result TEXT);")?;
    Ok(c)
}
pub fn within(root: &Path, rel: &str) -> Result<PathBuf> {
    let mut path = root.to_owned();
    for part in Path::new(rel).components() {
        ensure!(
            matches!(part, std::path::Component::Normal(_)),
            "目录路径异常"
        );
        path.push(part);
        ensure!(!path.is_symlink(), "照片库路径含有链接");
    }
    ensure!(path != root, "文件路径为空");
    Ok(path)
}
fn safe_name(name: &str) -> Result<String> {
    ensure!(
        !name.is_empty() && !name.contains(['/', '\\', '\0']) && name != "." && name != "..",
        "文件名无效"
    );
    let s = name.replace(['<', '>', ':', '"', '|', '?', '*'], "_");
    Ok(s)
}
fn taken_date(s: &str) -> Option<String> {
    let raw = s.get(..10)?.replace(':', "-");
    let date = NaiveDate::parse_from_str(&raw, "%Y-%m-%d").ok()?;
    Some(date.format("%Y-%m-%d").to_string())
}
fn metadata(path: &Path, item: &Item) -> (String, String) {
    let mut info = Vec::new();
    let mut date = None;
    if kind(&item.name) == Some("photo") {
        if let Ok(f) = File::open(path) {
            if let Ok(exif) = exif::Reader::new().read_from_container(&mut BufReader::new(f)) {
                use exif::Tag;
                if let Some(f) = exif.get_field(Tag::DateTimeOriginal, exif::In::PRIMARY) {
                    if let exif::Value::Ascii(v) = &f.value {
                        date = v
                            .first()
                            .and_then(|x| taken_date(&String::from_utf8_lossy(x)));
                    }
                }
                for tag in [
                    Tag::DateTimeOriginal,
                    Tag::Model,
                    Tag::FNumber,
                    Tag::ExposureTime,
                    Tag::FocalLength,
                    Tag::GPSLatitude,
                    Tag::GPSLongitude,
                ] {
                    if let Some(f) = exif.get_field(tag, exif::In::PRIMARY) {
                        info.push(format!("{}  {}", tag, f.display_value().with_unit(&exif)))
                    }
                }
            }
        }
    }
    if date.is_none() {
        date = taken_date(&item.date);
        if date.is_some() {
            info.push(format!("设备日期  {}", item.date))
        }
    }
    (date.unwrap_or_default(), info.join("\n"))
}
#[derive(Default, Clone, Serialize, Deserialize, Debug)]
pub struct Report {
    pub added: u64,
    pub restored: u64,
    pub skipped: u64,
    pub checked: u64,
    pub failed: u64,
    pub ignored: u64,
    pub errors: Vec<String>,
    pub stopped: bool,
}
impl Report {
    pub fn error(&mut self, message: String) {
        self.failed += 1;
        if self.errors.len() < 50 {
            self.errors.push(message)
        }
    }
}
#[derive(Clone, Serialize, Default)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub file: String,
    pub bytes: u64,
    pub size: u64,
}

pub struct Job<'a> {
    pub root: &'a Path,
    pub db: &'a Connection,
    pub stop: &'a AtomicBool,
    pub progress: &'a dyn Fn(Progress),
}
struct Sink<'a> {
    file: &'a mut File,
    hash: Sha256,
    state: Progress,
    job: &'a Job<'a>,
}
impl Write for Sink<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.job.stop.load(Ordering::Relaxed) {
            return Err(io::Error::other("已暂停"));
        }
        if self.state.bytes + b.len() as u64 > self.state.size {
            return Err(io::Error::other("实际长度超过设备报告值"));
        }
        let n = self.file.write(b)?;
        self.hash.update(&b[..n]);
        self.state.bytes += n as u64;
        if self.state.bytes % 1048576 < n as u64 {
            (self.job.progress)(self.state.clone())
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
fn publish(tmp: NamedTempFile, path: &Path) -> Result<()> {
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}
fn available(path: &Path, size: u64) -> Result<()> {
    ensure!(
        fs2::available_space(path)? >= size.saturating_add(16 * 1024 * 1024),
        "剩余空间不足"
    );
    Ok(())
}
impl Job<'_> {
    pub fn backup(&self, device: &Device, src: &dyn Source) -> Result<Report> {
        let items = src.list()?;
        ensure!(
            !items.is_empty(),
            "未发现可读资源，请检查解锁、信任授权或来源目录"
        );
        let mut report = Report::default();
        // For the first import reserve enough space for the complete visible list.
        // Later runs check each outstanding transfer, including repairs.
        if !self
            .db
            .query_row("SELECT EXISTS(SELECT 1 FROM entries)", [], |r| {
                r.get::<_, bool>(0)
            })?
        {
            let required = items
                .iter()
                .filter(|i| kind(&i.name).is_some())
                .fold(0u64, |sum, i| sum.saturating_add(i.size));
            let free = fs2::available_space(self.root)?;
            ensure!(
                free >= required.saturating_add(16 * 1024 * 1024),
                "空间不足，首次备份约需 {:.1} GB，当前可用 {:.1} GB。请选择其他磁盘。",
                required as f64 / 1e9,
                free as f64 / 1e9
            );
        }
        let mut seen = std::collections::HashSet::new();
        for (done, item) in items.iter().enumerate() {
            if self.stop.load(Ordering::Relaxed) {
                report.stopped = true;
                break;
            }
            let p = Progress {
                done,
                total: items.len(),
                file: item.name.clone(),
                bytes: 0,
                size: item.size,
            };
            (self.progress)(p.clone());
            if kind(&item.name).is_none() {
                report.ignored += 1;
                continue;
            }
            if !seen.insert((&item.key, &item.name)) {
                report.error(format!("{} · 来源标识重复", item.name));
                continue;
            }
            if let Err(e) = self.import(device, src, item, p, &mut report) {
                if self.stop.load(Ordering::Relaxed) {
                    report.stopped = true;
                    break;
                }
                report.error(format!("{} · {e}", item.name));
                if e.to_string().contains("空间不足") || !self.root.join(META).is_dir() {
                    report.stopped = true;
                    break;
                }
            }
        }
        Ok(report)
    }

    fn import(
        &self,
        dev: &Device,
        src: &dyn Source,
        item: &Item,
        p: Progress,
        r: &mut Report,
    ) -> Result<()> {
        let name = safe_name(&item.name)?;
        ensure!(item.size > 0, "源文件为空或大小未知");
        let revision = digest(serde_json::to_vec(&(
            &item.revision,
            item.size,
            &item.name,
            &item.date,
        ))?);
        let key = digest(&item.key);
        let old:Option<(i64,String,String)>=self.db.query_row(
            "SELECT id,path,hash FROM entries WHERE device=?1 AND source=?2 AND revision=?3 ORDER BY id DESC LIMIT 1",
            params![dev.id,key,revision],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).optional()?;
        let mut missing = None;
        if let Some((id, path, hash)) = &old {
            let existing = within(self.root, path)?;
            if !existing.try_exists()? {
                missing = Some((existing, hash))
            } else if existing.is_file()
                && existing.metadata()?.len() == item.size
                && !item.revision.is_empty()
            {
                r.skipped += 1;
                return Ok(());
            } else if !existing.is_file() || existing.metadata()?.len() != item.size {
                r.error(format!("记录 {id} · 已有文件大小异常，保留现场"));
            }
        }
        available(self.root, item.size)?;
        let mut tmp = NamedTempFile::new_in(self.root.join(META))?;
        let mut sink = Sink {
            file: tmp.as_file_mut(),
            hash: Sha256::new(),
            state: p,
            job: self,
        };
        src.copy(item, &mut sink)?;
        ensure!(sink.state.bytes == item.size, "传输中断或文件长度不符");
        let hash = format!("{:x}", sink.hash.finalize());
        tmp.as_file().sync_all()?;
        ensure!(file_hash(tmp.path())? == hash, "回读校验失败");
        if let Some((path, expected)) = missing {
            if *expected == hash {
                fs::create_dir_all(path.parent().unwrap())?;
                publish(tmp, &path)?;
                r.restored += 1;
                return Ok(());
            }
            r.error(format!("{} · 历史原件缺失，来源内容已变更", item.name));
        }
        let (date, info) = metadata(tmp.path(), item);
        let folder = if date.is_empty() {
            "Unknown".to_owned()
        } else {
            date[..7].replace('-', "/")
        };
        let parent = within(self.root, &folder)?;
        fs::create_dir_all(&parent)?;
        let (stem, ext) = name.rsplit_once('.').context("缺少扩展名")?;
        let mut suffix = 0u32;
        let rel = loop {
            let rel = if suffix == 0 {
                format!("{folder}/{name}")
            } else {
                format!("{folder}/{stem}_{suffix}.{ext}")
            };
            let path = within(self.root, &rel)?;
            let claimed: Option<(String, String, String)> = self
                .db
                .query_row(
                    "SELECT device,source,hash FROM entries WHERE path=?1",
                    [&rel],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            if !path.try_exists()? && claimed.is_none() {
                publish(tmp, &path)?;
                break rel;
            }
            if path.is_file() && path.metadata()?.len() == item.size && file_hash(&path)? == hash {
                match claimed {
                    None => break rel, // A crash after publishing may have left the verified bytes unindexed.
                    Some((d, k, h)) if d == dev.id && k == key && h == hash => {
                        r.skipped += 1;
                        return Ok(());
                    }
                    _ => {}
                }
            }
            suffix += 1;
        };
        self.db.execute("INSERT INTO entries(device,label,source,revision,original,path,bytes,hash,taken,info,added,group_id)
            VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",params![dev.id,dev.name,key,revision,item.name,rel,i64::try_from(item.size)?,hash,date,info,Local::now().to_rfc3339(),item.group])?;
        r.added += 1;
        Ok(())
    }
    pub fn verify(&self) -> Result<Report> {
        let mut r = Report::default();
        let mut q = self.db.prepare("SELECT path,hash FROM entries")?;
        let entries = q
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (done, (path, expected)) in entries.iter().enumerate() {
            if self.stop.load(Ordering::Relaxed) {
                r.stopped = true;
                break;
            }
            (self.progress)(Progress {
                done,
                total: entries.len(),
                file: path.clone(),
                ..Default::default()
            });
            match within(self.root, path).and_then(|p| file_hash(&p)) {
                Ok(h) if h == *expected => r.checked += 1,
                Ok(_) => r.error(format!("{path} · 内容变化")),
                Err(e) => r.error(format!("{path} · 无法读取 {e}")),
            }
        }
        Ok(r)
    }
}

pub fn export_file(root: &Path, db: &Connection, id: i64, dest: &Path) -> Result<()> {
    let (rel, hash): (String, String) =
        db.query_row("SELECT path,hash FROM entries WHERE id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let source = within(root, &rel)?;
    let out = dest.join(source.file_name().context("无效路径")?);
    ensure!(!dest.starts_with(root), "请导出到照片库以外的文件夹");
    ensure!(!out.try_exists()?, "目标存在同名文件，请选择其他文件夹");
    let mut tmp = NamedTempFile::new_in(dest)?;
    io::copy(&mut File::open(source)?, &mut tmp)?;
    ensure!(
        file_hash(tmp.path())? == hash,
        "文件与历史摘要不符，导出已中止"
    );
    publish(tmp, &out)
}
