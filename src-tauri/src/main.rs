#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod engine;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod usb;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod usb;
use anyhow::{ensure, Context, Result};
use chrono::Local;
use engine::*;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::Duration,
};
use tauri::{menu::MenuBuilder, tray::TrayIconBuilder, AppHandle, Manager};
type Api<T> = Result<T, String>;
fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Config {
    root: PathBuf,
    marker: String,
    approved: HashSet<String>,
}
#[derive(Default, Serialize)]
struct Status {
    config: Config,
    devices: Vec<Device>,
    busy: bool,
    task: String,
    progress: Progress,
    result: Option<Report>,
    error: String,
    usb_error: String,
    generation: u64,
}
#[derive(Default)]
struct AppState {
    status: Mutex<Status>,
    stop: AtomicBool,
}

fn config_path(app: &AppHandle) -> Result<PathBuf> {
    let dir = app.path().app_config_dir()?;
    fs::create_dir_all(&dir)?;
    Ok(dir.join("library.json"))
}
fn save(app: &AppHandle, c: &Config) -> Result<()> {
    let path = config_path(app)?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(&serde_json::to_vec(c)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
fn database(c: &Config) -> Result<Connection> {
    ensure!(!c.root.as_os_str().is_empty(), "请先选择照片库");
    let meta = c.root.join(META);
    ensure!(
        c.root.canonicalize()? == c.root
            && meta.join("library.sqlite").is_file()
            && fs::read_to_string(meta.join("id"))? == c.marker,
        "找不到原照片库，请检查磁盘连接"
    );
    let db = open(&c.root)?;
    db.busy_timeout(Duration::from_secs(3))?;
    Ok(db)
}
#[tauri::command]
fn status(state: tauri::State<AppState>) -> Value {
    json!(&*state.status.lock().unwrap())
}
#[tauri::command]
async fn choose_library(app: AppHandle) -> Api<()> {
    let Some(parent) = rfd::AsyncFileDialog::new()
        .set_title("选择照片库的上级目录，或已有 PhotoNest 照片库")
        .pick_folder()
        .await
    else {
        return Ok(());
    };
    (|| -> Result<()> {
        let state = app.state::<AppState>();
        let mut s = state.status.lock().unwrap();
        ensure!(!s.busy, "请等待当前任务结束");
        let parent = parent.path().canonicalize()?;
        let root = if parent.join(META).is_dir() {
            parent
        } else {
            parent.join("PhotoNest")
        };
        ensure!(!root.is_symlink(), "不能使用符号链接作为照片库");
        let meta = root.join(META);
        if !meta.exists() {
            fs::create_dir_all(&root)?;
            ensure!(
                fs::read_dir(&root)?.next().is_none(),
                "PhotoNest 目录已有其他内容，请选择空目录"
            );
            fs::create_dir(&meta)?;
            fs::write(
                meta.join("id"),
                digest(format!("{root:?}{:?}", std::time::SystemTime::now())),
            )?;
            open(&root)?;
        }
        let c = Config {
            root: root.canonicalize()?,
            marker: fs::read_to_string(meta.join("id"))?,
            approved: HashSet::new(),
        };
        database(&c)?;
        save(&app, &c)?;
        s.config = c;
        s.generation += 1;
        s.result = None;
        s.error.clear();
        Ok(())
    })()
    .map_err(err)
}

enum Task {
    Import(PathBuf),
    Phone(String),
    Verify,
}
fn run(app: &AppHandle, task: Task) -> Result<()> {
    let state = app.state::<AppState>();
    let (config, label) = {
        let mut s = state.status.lock().unwrap();
        ensure!(!s.busy, "当前已有任务");
        database(&s.config)?;
        let label = match &task {
            Task::Import(path) => {
                ensure!(
                    !path.starts_with(&s.config.root) && !s.config.root.starts_with(path),
                    "来源文件夹与照片库不能相互包含"
                );
                "文件夹导入".to_owned()
            }
            Task::Phone(id) => {
                let d = s
                    .devices
                    .iter()
                    .find(|d| d.id == *id)
                    .context("手机已断开")?
                    .clone();
                let mut c = s.config.clone();
                if c.approved.insert(id.clone()) {
                    save(app, &c)?;
                    s.config = c
                }
                d.name
            }
            Task::Verify => "完整性检查".to_owned(),
        };
        s.busy = true;
        s.task = label.clone();
        s.progress = Progress::default();
        s.error.clear();
        s.result = None;
        state.stop.store(false, Ordering::Relaxed);
        (s.config.clone(), label)
    };
    let app = app.clone();
    thread::spawn(move || {
        let state = app.state::<AppState>();
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Report> {
                let db = database(&config)?;
                let lock = fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(config.root.join(META).join("job.lock"))?;
                fs2::FileExt::try_lock_exclusive(&lock).context("照片库有其他任务正在运行")?;
                db.execute(
                    "INSERT INTO runs(started,label,result) VALUES(?,?,NULL)",
                    params![Local::now().to_rfc3339(), label],
                )?;
                let run_id = db.last_insert_rowid();
                let update = |p| state.status.lock().unwrap().progress = p;
                let job = Job {
                    root: &config.root,
                    db: &db,
                    stop: &state.stop,
                    progress: &update,
                };
                let work = (|| -> Result<Report> {
                    match task {
                        Task::Verify => job.verify(),
                        Task::Import(path) => {
                            let name = path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            job.backup(
                                &Device {
                                    id: digest(path.to_string_lossy().as_bytes()),
                                    name,
                                },
                                &Folder(path),
                            )
                        }
                        Task::Phone(id) => {
                            let device = usb::devices()?
                                .into_iter()
                                .find(|d| digest(&d.id) == id)
                                .context("设备已断开")?;
                            let camera = usb::connect(&device.id)?;
                            job.backup(
                                &Device {
                                    id,
                                    name: device.name,
                                },
                                &camera,
                            )
                        }
                    }
                })();
                let report = work.unwrap_or_else(|e| {
                    let mut r = Report::default();
                    r.error(err(e));
                    r
                });
                db.execute(
                    "UPDATE runs SET result=? WHERE id=?",
                    params![serde_json::to_string(&report)?, run_id],
                )?;
                Ok(report)
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("任务意外中断，请检查后重试")));
        let mut s = state.status.lock().unwrap();
        s.busy = false;
        s.generation += 1;
        match result {
            Ok(report) => s.result = Some(report),
            Err(e) => s.error = err(e),
        }
    });
    Ok(())
}
#[tauri::command]
async fn import_folder(app: AppHandle) -> Api<()> {
    if let Some(p) = rfd::AsyncFileDialog::new()
        .set_title("选择包含照片的来源文件夹")
        .pick_folder()
        .await
    {
        run(
            &app,
            Task::Import(p.path().canonicalize().map_err(|e| e.to_string())?),
        )
        .map_err(err)?;
    }
    Ok(())
}
#[tauri::command]
fn backup(app: AppHandle, id: String) -> Api<()> {
    run(&app, Task::Phone(id)).map_err(err)
}
#[tauri::command]
fn verify(app: AppHandle) -> Api<()> {
    run(&app, Task::Verify).map_err(err)
}
#[tauri::command]
fn pause(s: tauri::State<AppState>) {
    s.stop.store(true, Ordering::Relaxed)
}
#[tauri::command]
fn disconnect_auto(app: AppHandle, id: String) -> Api<()> {
    let state = app.state::<AppState>();
    let mut s = state.status.lock().unwrap();
    let mut c = s.config.clone();
    c.approved.remove(&id);
    save(&app, &c).map_err(err)?;
    s.config = c;
    Ok(())
}
fn monitor(app: AppHandle) {
    let mut previous = HashSet::new();
    loop {
        let state = app.state::<AppState>();
        match usb::devices() {
            Ok(mut devices) => {
                for dev in &mut devices {
                    dev.id = digest(&dev.id)
                }
                let mut s = state.status.lock().unwrap();
                s.usb_error.clear();
                previous.retain(|id| devices.iter().any(|d| &d.id == id));
                let next = devices
                    .iter()
                    .find(|d| {
                        !previous.contains(&d.id) && s.config.approved.contains(&d.id) && !s.busy
                    })
                    .map(|d| d.id.clone());
                previous.extend(
                    devices
                        .iter()
                        .filter(|d| !s.config.approved.contains(&d.id))
                        .map(|d| d.id.clone()),
                );
                s.devices = devices;
                drop(s);
                if let Some(id) = next {
                    previous.insert(id.clone());
                    if let Err(e) = run(&app, Task::Phone(id)) {
                        state.status.lock().unwrap().error = err(e)
                    }
                }
            }
            Err(e) => state.status.lock().unwrap().usb_error = err(e),
        }
        thread::sleep(Duration::from_secs(2))
    }
}
#[tauri::command]
async fn library(app: AppHandle) -> Api<Value> {
    tauri::async_runtime::spawn_blocking(move||->Result<Value>{
        let config=app.state::<AppState>().status.lock().unwrap().config.clone();
        let db=database(&config)?;
        let mut stmt=db.prepare("SELECT id,device,label,original,path,bytes,taken,info,added,group_id FROM entries ORDER BY id DESC")?;
        let entries=stmt.query_map([],|row|{
            let name:String=row.get(3)?;
            Ok(json!({"id":row.get::<_,i64>(0)?,"device":row.get::<_,String>(1)?,"label":row.get::<_,String>(2)?,
                "kind":kind(&name),"original":name,"path":row.get::<_,String>(4)?,"size":row.get::<_,i64>(5)?,
                "date":row.get::<_,String>(6)?,"info":row.get::<_,String>(7)?,"added":row.get::<_,String>(8)?,
                "group":row.get::<_,String>(9)?}))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut stmt=db.prepare("SELECT started,label,result FROM runs ORDER BY id DESC LIMIT 100")?;
        let runs=stmt.query_map([],|row|{
            let result:Option<String>=row.get(2)?;
            Ok(json!({"started":row.get::<_,String>(0)?,"label":row.get::<_,String>(1)?,
                "result":result.and_then(|s|serde_json::from_str::<Value>(&s).ok())}))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({"entries":entries,"runs":runs,"free":fs2::available_space(&config.root)?}))
    }).await.map_err(|e|e.to_string())?.map_err(err)
}
#[tauri::command]
fn preview(app: AppHandle, id: i64) -> Api<PathBuf> {
    (|| -> Result<PathBuf> {
        let c = app
            .state::<AppState>()
            .status
            .lock()
            .unwrap()
            .config
            .clone();
        let rel: String =
            database(&c)?.query_row("SELECT path FROM entries WHERE id=?", [id], |r| r.get(0))?;
        ensure!(matches!(kind(&rel), Some("photo" | "video")), "不支持预览");
        let path = within(&c.root, &rel)?;
        ensure!(path.is_file(), "找不到本地文件");
        app.asset_protocol_scope().allow_file(&path)?;
        Ok(path)
    })()
    .map_err(err)
}
#[tauri::command]
async fn export(app: AppHandle, id: i64) -> Api<bool> {
    let Some(dest) = rfd::AsyncFileDialog::new()
        .set_title("选择导出目录")
        .pick_folder()
        .await
    else {
        return Ok(false);
    };
    let c = app
        .state::<AppState>()
        .status
        .lock()
        .unwrap()
        .config
        .clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<bool> {
        export_file(&c.root, &database(&c)?, id, &dest.path().canonicalize()?)?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}
fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
fn main() {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            status,
            choose_library,
            import_folder,
            backup,
            verify,
            pause,
            library,
            preview,
            export,
            disconnect_auto
        ])
        .setup(|app| {
            let data = app.state::<AppState>();
            if let Ok(bytes) = fs::read(config_path(app.handle())?) {
                let mut s = data.status.lock().unwrap();
                match serde_json::from_slice(&bytes) {
                    Ok(c) => s.config = c,
                    Err(_) => s.error = "配置读取失败，请重新选择照片库".into(),
                }
            }
            let menu = MenuBuilder::new(app)
                .text("show", "打开 PhotoNest")
                .text("pause", "暂停当前任务")
                .separator()
                .text("quit", "退出 PhotoNest")
                .build()?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("PhotoNest")
                .menu(&menu)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "show" => show(app),
                    "pause" => pause(app.state()),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            let handle = app.handle().clone();
            thread::spawn(move || monitor(handle));
            Ok(())
        })
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("启动 PhotoNest 失败");
}

#[cfg(test)]
mod tests;
