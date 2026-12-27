import { createRoot } from "react-dom/client";
import { useState, useEffect, useMemo, useCallback } from "react";
import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import {
  Images,
  LayoutDashboard,
  HardDrive,
  History,
  ShieldCheck,
  Settings2,
  FolderPlus,
  ArrowRight,
  Film,
  AlertCircle,
  Pause,
  Smartphone,
  Camera,
  FolderOpen,
  Search,
  X,
  ChevronLeft,
  ChevronRight,
  Download,
  Image,
  ZoomIn,
  ZoomOut,
  RefreshCw,
  Usb,
  Archive,
  FileCheck2,
} from "lucide-react";
import art from "./scenery.svg";
import "./style.css";

type Entry = {
  id: number;
  device: string;
  label: string;
  kind: "photo" | "video" | "sidecar";
  original: string;
  path: string;
  date: string;
  added: string;
  size: number;
  info: string;
  group: string;
};
type Report = {
  added: number;
  restored: number;
  checked: number;
  skipped: number;
  failed: number;
  ignored: number;
  errors: string[];
  stopped: boolean;
};
type Run = { started: string; label: string; result: Report | null };
type Status = {
  config: { root: string; approved: string[]; marker: string };
  devices: { name: string; id: string }[];
  busy: boolean;
  error: string;
  usb_error: string;
  task: string;
  progress: {
    done: number;
    total: number;
    file: string;
    bytes: number;
    size: number;
  };
  result: Report | null;
  generation: number;
};
type Library = { entries: Entry[]; runs: Run[]; free: number };
const blank: Library = { entries: [], runs: [], free: 0 };
const pages = [
  ["概览", LayoutDashboard],
  ["照片库", Images],
  ["备份历史", History],
  ["完整性检查", ShieldCheck],
  ["设置", Settings2],
] as const;
const bytes = (n: number) => {
  const idx = Math.min(4, Math.max(0, Math.floor(Math.log10(n || 1) / 3)));
  return (
    (n / 1000 ** idx).toFixed(idx === 0 ? 0 : 1) +
    " " +
    ["B", "KB", "MB", "GB", "TB"][idx]
  );
};
const dateTime = (d: string) => d.slice(0, 16).replace("T", " ");
const summary = (r: Report) =>
  [
    r.checked
      ? "已校验 " + r.checked + " 个文件"
      : "新增 " + r.added + " 个文件",
    r.restored && "补回 " + r.restored,
    r.skipped && "已跳过 " + r.skipped,
    r.ignored && "未支持 " + r.ignored,
    r.failed && "异常 " + r.failed,
    r.stopped && "已暂停",
  ]
    .filter(Boolean)
    .join(" · ");
function Media({ item, full = false }: { item: Entry; full?: boolean }) {
  const [src, setSrc] = useState(""),
    [broken, setBroken] = useState(false);
  useEffect(() => {
    let valid = true;
    setBroken(false);
    setSrc("");
    invoke<string>("preview", { id: item.id })
      .then((p) => {
        if (valid) setSrc(convertFileSrc(p));
      })
      .catch(() => {
        if (valid) setBroken(true);
      });
    return () => {
      valid = false;
    };
  }, [item.id]);
  const VideoIcon = item.kind === "video" ? Film : Image;
  if (broken || !src)
    return (
      <div className="placeholder">
        <VideoIcon size={25} />
        {broken && (
          <small>
            {full
              ? "暂时无法预览，请检查原文件或导出查看"
              : item.original.split(".").pop()}
          </small>
        )}
      </div>
    );
  return item.kind === "video" ? (
    <video
      src={src}
      onError={() => setBroken(true)}
      controls={full}
      muted={!full}
      preload="metadata"
    />
  ) : (
    <img
      src={src}
      alt={item.original}
      loading="lazy"
      onError={() => setBroken(true)}
    />
  );
}
function HistoryList({ runs }: { runs: Run[] }) {
  return runs.length ? (
    <div className="card rows">
      {runs.map((r, i) => (
        <details key={i}>
          <summary>
            <span className="symbol">
              <History />
            </span>
            <div>
              <b>{r.label}</b>
              <small>{dateTime(r.started)}</small>
            </div>
            <span className="flex" />
            <span
              className={
                r.result?.failed || !r.result || r.result.stopped ? "warn" : ""
              }
            >
              {r.result ? summary(r.result) : "尚未完成"}
            </span>
          </summary>
          <p>{r.result?.errors.join("\n") || "此记录没有其他异常详情。"}</p>
        </details>
      ))}
    </div>
  ) : (
    <Empty
      title="还没有任务记录"
      desc="开始导入或检查后，这里会显示每次任务的结果。"
    />
  );
}
function Empty({ title, desc }: { title: string; desc: string }) {
  return (
    <div className="empty">
      <Images size={28} />
      <b>{title}</b>
      <span>{desc}</span>
    </div>
  );
}
function App() {
  const [page, go] = useState(0),
    [s, setStatus] = useState<Status>(),
    [lib, setLib] = useState<Library>(blank);
  const [msg, notify] = useState(""),
    [query, search] = useState(""),
    [type, filter] = useState("all"),
    [device, selectDevice] = useState(""),
    [sort, setSort] = useState("date");
  const [selected, select] = useState<Entry>(),
    [limit, more] = useState(48),
    [zoom, setZoom] = useState(1),
    [waiting, setWaiting] = useState(false);
  const root = s?.config.root,
    active = s?.busy || waiting,
    dev = s?.devices[0],
    pr = s?.progress,
    has = !!root;
  const refresh = useCallback(async () => {
    if (isTauri()) setStatus(await invoke<Status>("status"));
  }, []);
  useEffect(() => {
    refresh().catch((e) => notify(String(e)));
    const timer = setInterval(() => refresh().catch(() => {}), 700);
    return () => clearInterval(timer);
  }, [refresh]);
  useEffect(() => {
    if (!root) return;
    let valid = true;
    invoke<Library>("library")
      .then((x) => {
        if (valid) setLib(x);
      })
      .catch((e) => {
        if (valid) {
          setLib(blank);
          notify(String(e));
        }
      });
    return () => {
      valid = false;
    };
  }, [root, s?.generation]);
  useEffect(() => {
    select(undefined);
    setLib(blank);
    selectDevice("");
  }, [root]);
  const act = async (cmd: string, args?: Record<string, unknown>) => {
    if (!isTauri()) {
      notify("当前为网页预览。请使用 PhotoNest 桌面客户端访问本地文件。");
      return;
    }
    setWaiting(true);
    notify("");
    try {
      const result = await invoke(cmd, args);
      if (result === true) notify("原文件已导出");
      await refresh();
    } catch (e) {
      notify(String(e));
    } finally {
      setWaiting(false);
    }
  };
  const list = useMemo(
    () => lib.entries.filter((e) => e.kind !== "sidecar"),
    [lib],
  );
  const visible = useMemo(() => {
    let data = list.filter(
      (i) =>
        (!device || device === i.device) &&
        (type === "all" || type === i.kind) &&
        i.original.toLowerCase().includes(query.toLowerCase()),
    );
    if (sort === "date") data.sort((a, b) => b.date.localeCompare(a.date));
    return data;
  }, [list, device, query, type, sort]);
  const stats = useMemo(
    () => ({
      photos: list.filter((i) => i.kind === "photo").length,
      total: lib.entries.reduce((v, i) => v + i.size, 0),
      devices: [...new Map(list.map((i) => [i.device, i.label])).entries()],
    }),
    [list, lib],
  );
  const position = selected
    ? visible.findIndex((i) => i.id === selected.id)
    : -1;
  const step = (delta: number) => {
    if (visible[position + delta]) select(visible[position + delta]);
  };
  useEffect(() => {
    setZoom(1);
  }, [selected]);
  useEffect(() => {
    const fn = (e: KeyboardEvent) => {
      if (!selected) return;
      if (e.key === "Escape") select(undefined);
      if (e.key === "ArrowLeft") step(-1);
      if (e.key === "ArrowRight") step(1);
    };
    document.addEventListener("keydown", fn);
    return () => document.removeEventListener("keydown", fn);
  });
  const pct = pr?.total
    ? Math.floor(
        (100 * (pr.done + (pr.size ? pr.bytes / pr.size : 0))) / pr.total,
      )
    : 0;
  const approved = dev && s?.config.approved.includes(dev.id);
  const choose = () => act("choose_library");
  const folder = (
    <button disabled={active || !has} onClick={() => act("import_folder")}>
      <FolderPlus />
      从文件夹导入
    </button>
  );
  const phoneButton = (d: { name: string; id: string }) => (
    <button
      className="primary"
      disabled={active}
      onClick={() => act("backup", { id: d.id })}
    >
      {s?.config.approved.includes(d.id) ? "立即备份" : "信任并自动备份"}
      <ArrowRight />
    </button>
  );
  const r = s?.result;

  return (
    <div className="layout">
      <aside>
        <div className="brand">
          <span className="logo">
            <Image size={22} />
          </span>
          PhotoNest
        </div>
        <nav>
          {pages.slice(0, 2).map(([name, Icon], i) => (
            <button
              key={name}
              className={page === i ? "on" : ""}
              onClick={() => go(i)}
            >
              <Icon />
              {name}
              {i === 1 && !!list.length && <small>{list.length}</small>}
            </button>
          ))}
          <label>备份管理</label>
          {pages.slice(2, 4).map(([name, Icon], i) => (
            <button
              key={name}
              className={page === i + 2 ? "on" : ""}
              onClick={() => go(i + 2)}
            >
              <Icon />
              {name}
            </button>
          ))}
        </nav>
        <div className="flex" />
        <div className="disk">
          <HardDrive />
          <div>
            <b>{has ? "本机照片库" : "照片库未设置"}</b>
            <small>{has ? "可用 " + bytes(lib.free) : "尚未选择位置"}</small>
          </div>
        </div>
        <button className={page === 4 ? "on" : ""} onClick={() => go(4)}>
          <Settings2 />
          设置
        </button>
      </aside>
      <main>
        <header>
          <h1>{pages[page][0]}</h1>
          <span className="flex" />
          <span className="usb">
            <i className={dev ? "dot ready" : "dot"} />
            {dev ? dev.name : "未连接设备"}
          </span>
          {page !== 4 && has && folder}
        </header>
        {msg && (
          <button className="toast" onClick={() => notify("")}>
            {msg}
            <X />
          </button>
        )}
        {(s?.error || s?.usb_error) && (
          <div className="banner warn">
            <AlertCircle />
            {s.error || s.usb_error}
          </div>
        )}
        {s?.busy && (
          <div className="card task">
            <div className="row">
              <RefreshCw className="spin" />
              <b>{s.task}</b>
              <span className="flex" />
              {pr?.total ? pct + "%" : "正在扫描…"}
              <button onClick={() => act("pause")}>
                <Pause />
                暂停
              </button>
            </div>
            <progress value={pct} max="100" />
            <small>
              {pr?.file} {pr?.total ? pr.done + " / " + pr.total : ""}{" "}
              {pr?.size ? bytes(pr.bytes) + " / " + bytes(pr.size) : ""}
            </small>
          </div>
        )}
        {!s?.busy && r && (
          <div
            className={
              "banner " + (r.failed || r.stopped || r.ignored ? "warn" : "")
            }
          >
            <FileCheck2 />
            {summary(r)}
            <span className="flex" />
            <button onClick={() => go(2)}>查看记录</button>
          </div>
        )}
        {page === 0 && (
          <>
            <section className="hero">
              <div>
                <div className="eyebrow">
                  <Usb size={15} /> USB 本地备份
                </div>
                <h2>
                  {!has ? "设置你的照片库" : dev ? dev.name : "连接你的 iPhone"}
                </h2>
                <p>
                  {!has
                    ? "选择电脑或移动硬盘上的文件夹，原片和视频将保存在这里。"
                    : dev
                      ? approved
                        ? "已开启自动备份。接入这台设备时会检查新增和缺失的文件。"
                        : "确认设备后开始备份。请解锁手机，按提示信任这台电脑。"
                      : "用数据线连接并解锁手机。已确认的设备将在连接后自动备份。"}
                </p>
                {!has ? (
                  <button
                    className="primary"
                    disabled={active}
                    onClick={choose}
                  >
                    <FolderOpen />
                    选择存储位置
                    <ArrowRight />
                  </button>
                ) : dev ? (
                  phoneButton(dev)
                ) : (
                  <span className="waiting">
                    <i className="dot ready" />
                    正在等待 USB 连接
                  </span>
                )}
              </div>
              <img src={art} alt="手机与本地照片" />
            </section>
            <div className="metrics">
              {[
                [Camera, "照片", stats.photos.toLocaleString()],
                [Film, "视频", (list.length - stats.photos).toLocaleString()],
                [Archive, "备份容量", bytes(stats.total)],
              ].map(([Icon, name, n]) => {
                const I = Icon as typeof Camera;
                return (
                  <div className="card stat" key={String(name)}>
                    <span className="symbol">
                      <I />
                    </span>
                    <div>
                      <small>{String(name)}</small>
                      <strong>{String(n)}</strong>
                    </div>
                  </div>
                );
              })}
            </div>
            <div className="row heading">
              <h3>最近导入</h3>
              <span className="flex" />
              {!!list.length && (
                <button
                  className="link"
                  onClick={() => {
                    setSort("added");
                    go(1);
                  }}
                >
                  查看全部 <ArrowRight />
                </button>
              )}
            </div>
            {list.length ? (
              <div className="grid recent">
                {list.slice(0, 6).map((i) => (
                  <button
                    key={i.id}
                    onClick={() => {
                      filter("all");
                      search("");
                      selectDevice("");
                      setSort("added");
                      select(i);
                    }}
                  >
                    <Media item={i} />
                  </button>
                ))}
              </div>
            ) : (
              <Empty
                title="还没有导入照片"
                desc={
                  has
                    ? "连接手机或从文件夹导入，最近的照片将在这里显示。"
                    : "设置照片库后，即可通过 USB 或本地文件夹导入。"
                }
              />
            )}
          </>
        )}
        {page === 1 && (
          <>
            <div className="row tools">
              <div className="search">
                <Search />
                <input
                  placeholder="搜索文件名"
                  value={query}
                  onChange={(e) => search(e.target.value)}
                />
              </div>
              <select value={type} onChange={(e) => filter(e.target.value)}>
                <option value="all">全部媒体</option>
                <option value="photo">照片</option>
                <option value="video">视频</option>
              </select>
              <select
                value={device}
                onChange={(e) => selectDevice(e.target.value)}
              >
                <option value="">所有来源</option>
                {stats.devices.map(([id, n]) => (
                  <option key={id} value={id}>
                    {n} · {id.slice(0, 4)}
                  </option>
                ))}
              </select>
              <select value={sort} onChange={(e) => setSort(e.target.value)}>
                <option value="date">按日期</option>
                <option value="added">最近导入</option>
              </select>
            </div>
            {visible.length ? (
              <div className="grid">
                {visible.slice(0, limit).map((i, n) => {
                  const day = (x: Entry) =>
                    sort === "date" ? x.date : x.added.slice(0, 10);
                  return (
                    <div className="cell" key={i.id}>
                      {(!n || day(visible[n - 1]) !== day(i)) && (
                        <h3>{day(i) || "日期未知"}</h3>
                      )}
                      <button title={i.original} onClick={() => select(i)}>
                        <Media item={i} />
                        {i.kind === "video" && <Film />}
                      </button>
                    </div>
                  );
                })}
              </div>
            ) : (
              <Empty
                title={list.length ? "没有匹配的照片" : "照片库为空"}
                desc={
                  list.length
                    ? "更改筛选条件试试。"
                    : "成功导入后可以离线浏览。"
                }
              />
            )}
            {visible.length > limit && (
              <button className="more" onClick={() => more(limit + 48)}>
                加载更多
              </button>
            )}
          </>
        )}
        {page === 2 && <HistoryList runs={lib.runs} />}
        {page === 3 && (
          <>
            <div className="card panel">
              <ShieldCheck size={32} />
              <h2>检查本地文件</h2>
              <p>
                逐个读取 {lib.entries.length} 个归档文件，核对 SHA-256
                摘要。检查只读取本地副本，不修改原件。缺失的文件可在重新连接原设备时补回。
              </p>
              <button
                className="primary"
                disabled={active || !lib.entries.length}
                onClick={() => act("verify")}
              >
                <FileCheck2 />
                开始检查
              </button>
            </div>
            <h3>检查记录</h3>
            <HistoryList
              runs={lib.runs.filter((r) => r.label === "完整性检查")}
            />
          </>
        )}
        {page === 4 && (
          <>
            <h3>照片库存储位置</h3>
            <section className="card panel">
              <b>{root || "尚未选择照片库"}</b>
              <p>
                系统会在所选位置创建 PhotoNest
                文件夹。原文件按年月保存，未知日期归入
                Unknown。切换位置不会移动或删除原库文件。
              </p>
              <div className="row">
                <button disabled={active} onClick={choose}>
                  <FolderOpen />
                  {has ? "切换照片库" : "选择存储位置"}
                </button>
                {folder}
              </div>
            </section>
            <h3>设备与自动备份</h3>
            <div className="card panel">
              <p>
                仅在 PhotoNest
                运行时自动备份已确认设备。关闭窗口后仍在菜单栏或托盘运行。手机删除的文件会继续保留在电脑上。
              </p>
              {s?.devices.map((d) => (
                <div className="row" key={d.id}>
                  <Smartphone />
                  {d.name}
                  <span className="flex" />
                  {s.config.approved.includes(d.id) ? (
                    <button
                      onClick={() => act("disconnect_auto", { id: d.id })}
                    >
                      关闭自动备份
                    </button>
                  ) : (
                    has && phoneButton(d)
                  )}
                </div>
              ))}
              {!dev && <b>尚未连接设备</b>}
            </div>
            <h3>原件与隐私</h3>
            <div className="card panel">
              <p>
                照片库为未加密的普通文件夹。建议在手机的照片传输设置中选择“保留原片”。USB
                只能备份系统提供的资源，锁定的隐藏相簿和部分编辑版本可能不可见。文件校验不代表所有手机项目都可读取。
              </p>
            </div>
          </>
        )}
      </main>
      {selected && (
        <div className="viewer">
          <section>
            <button className="close" onClick={() => select(undefined)}>
              <X />
            </button>
            <button disabled={position <= 0} onClick={() => step(-1)}>
              <ChevronLeft />
            </button>
            <div className="frame">
              <div
                style={{ width: zoom * 100 + "%", height: zoom * 100 + "%" }}
              >
                <Media item={selected} full />
              </div>
            </div>
            <button
              disabled={position < 0 || position >= visible.length - 1}
              onClick={() => step(1)}
            >
              <ChevronRight />
            </button>
            {selected.kind === "photo" && (
              <div className="zoom">
                <button onClick={() => setZoom(Math.max(1, zoom - 0.5))}>
                  <ZoomOut />
                </button>
                {zoom * 100}%
                <button onClick={() => setZoom(Math.min(4, zoom + 0.5))}>
                  <ZoomIn />
                </button>
              </div>
            )}
          </section>
          <article>
            <h3>{selected.original}</h3>
            <p>
              {selected.date || "日期未知"} · {bytes(selected.size)}
            </p>
            <p>{selected.label}</p>
            <p>{selected.path}</p>
            <p>{selected.info || "没有额外的拍摄参数"}</p>
            <button
              onClick={() => act("export", { id: selected.id })}
              disabled={waiting}
            >
              <Download />
              导出原文件
            </button>
          </article>
        </div>
      )}
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
