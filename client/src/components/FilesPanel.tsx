import { useCallback, useEffect, useRef, useState } from "react";
import * as api from "../api/client";
import type { FileEntry, FolderDir } from "../api/types";
import { baseName, fmtSize, imageType, newestFirst, notBackedUp, previewKind, validUploadName } from "../logic/files";
import { ageStr, minutesSince } from "../logic/format";
import { FILE_EVENT, clearPendingOpen, takePendingOpen } from "../logic/markdown";
import { toast } from "../store/actions";
import { Md } from "./Md";
import { Btn, LinkBtn, Modal } from "./Primitives";

type Lists = Partial<Record<FolderDir, FileEntry[]>>;

interface Preview {
  entry: FileEntry;
  frame?: string;
  md?: string;
  text?: string;
  url?: string;
  error?: string;
}

function msg(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function PreviewModal({ topic, preview, onClose }: { topic: number; preview: Preview; onClose: () => void }) {
  const { entry } = preview;
  useEffect(() => {
    const url = preview.url;
    return () => {
      if (url) URL.revokeObjectURL(url);
    };
  }, [preview.url]);
  const openDesktop = () =>
    api
      .openFolderFile(topic, entry.path)
      .catch((e: unknown) => toast(e instanceof api.ApiError && e.status === 409 ? "No display on the Nier machine" : `Could not open: ${msg(e)}`));
  return (
    <Modal id="fprev" className="wide" onClose={onClose}>
      <div className="mbox wide">
        <div className="fph">
          <b title={entry.path}>{baseName(entry.path)}</b>
          <Btn small data-act="open-desktop" onClick={() => void openDesktop()}>
            Open on desktop
          </Btn>
          <Btn small variant="ghost" data-act="close-preview" onClick={onClose}>
            Close
          </Btn>
        </div>
        <div className="fpb" id="filePreview">
          {preview.error && <p className="note">{preview.error}</p>}
          {preview.frame && <iframe title={entry.path} sandbox="allow-scripts" src={preview.frame} />}
          {preview.md !== undefined && <Md source={preview.md} />}
          {preview.text !== undefined && <pre className="fpt">{preview.text}</pre>}
          {preview.url && <img src={preview.url} alt={baseName(entry.path)} />}
        </div>
      </div>
    </Modal>
  );
}

function Row({ topic, e, now, onOpen, onPreview }: { topic: number; e: FileEntry; now: number; onOpen: (e: FileEntry) => void; onPreview: (e: FileEntry) => void }) {
  const kind = previewKind(e.path);
  const previewable = kind !== "other";
  return (
    <li className="fr" data-path={e.path}>
      <button className="frn" title={e.path} onClick={() => (previewable ? onPreview(e) : onOpen(e))}>
        {baseName(e.path)}
      </button>
      {notBackedUp(e) && (
        <span className="nbk" title="Not backed up">
          not backed up
        </span>
      )}
      <span className="age" title={fmtSize(e.size)}>
        {ageStr(minutesSince(e.mtime, now))}
      </span>
      {previewable && (
        <LinkBtn aria-label={`Open ${baseName(e.path)} on desktop`} data-topic={topic} onClick={() => onOpen(e)}>
          Open
        </LinkBtn>
      )}
    </li>
  );
}

export function FilesPanel({ topic }: { topic: number }) {
  const [lists, setLists] = useState<Lists>({});
  const [drag, setDrag] = useState(false);
  const [busy, setBusy] = useState(false);
  const [conflict, setConflict] = useState<{ name: string; data: ArrayBuffer }[]>([]);
  const [note, setNote] = useState("");
  const [preview, setPreview] = useState<Preview | null>(null);
  const [workOpen, setWorkOpen] = useState(false);
  const now = Date.now();
  const picker = useRef<HTMLInputElement>(null);
  const live = useRef(topic);
  live.current = topic;

  const load = useCallback(
    (dir: FolderDir) =>
      api
        .listFolder(topic, dir)
        .then((list) => {
          if (live.current === topic) setLists((l) => ({ ...l, [dir]: newestFirst(list) }));
        })
        .catch((e: unknown) => setNote(msg(e))),
    [topic],
  );

  useEffect(() => {
    setLists({});
    setNote("");
    setConflict([]);
    setPreview(null);
    setWorkOpen(false);
    void load("outputs");
    void load("in");
  }, [topic, load]);

  const upload = async (files: File[]) => {
    setBusy(true);
    setNote("");
    const clash: { name: string; data: ArrayBuffer }[] = [];
    for (const f of files) {
      if (!validUploadName(f.name)) {
        setNote(`${f.name}: name not allowed`);
        continue;
      }
      const data = await f.arrayBuffer();
      try {
        await api.uploadFile(topic, f.name, data, false);
      } catch (e) {
        if (e instanceof api.ApiError && e.status === 409) clash.push({ name: f.name, data });
        else setNote(`${f.name}: ${msg(e)}`);
      }
    }
    setConflict(clash);
    setBusy(false);
    await load("in");
  };

  const replace = async (c: { name: string; data: ArrayBuffer }) => {
    try {
      await api.uploadFile(topic, c.name, c.data, true);
      setConflict((x) => x.filter((y) => y.name !== c.name));
      await load("in");
    } catch (e) {
      setNote(`${c.name}: ${msg(e)}`);
    }
  };

  const openDesktop = (e: FileEntry) =>
    void api.openFolderFile(topic, e.path).catch((err: unknown) => toast(err instanceof api.ApiError && err.status === 409 ? "No display on the Nier machine" : `Could not open: ${msg(err)}`));

  const show = async (e: FileEntry) => {
    const kind = previewKind(e.path);
    setPreview({ entry: e });
    try {
      if (kind === "html") {
        setPreview({ entry: e, frame: await api.previewUrl(topic, e.path) });
        return;
      }
      const blob = await api.fetchRaw(topic, e.path);
      if (kind === "image") setPreview({ entry: e, url: URL.createObjectURL(new Blob([blob], { type: imageType(e.path) })) });
      else {
        const text = await blob.text();
        setPreview({ entry: e, ...(kind === "md" ? { md: text } : { text }) });
      }
    } catch (err) {
      setPreview({ entry: e, error: err instanceof api.ApiError && err.status === 413 ? "Too large to preview. Open it on desktop." : msg(err) });
    }
  };

  const showRef = useRef(show);
  showRef.current = show;

  useEffect(() => {
    const open = (path: string) => {
      const dir = path.split("/")[0];
      const entry: FileEntry = { path, size: 0, mtime: Date.now(), dir, backed_up: true };
      if (previewKind(path) === "other") {
        void api
          .openFolderFile(topic, path)
          .catch((err: unknown) => toast(err instanceof api.ApiError && err.status === 409 ? "No display on the Nier machine" : `Could not open: ${msg(err)}`));
      } else void showRef.current(entry);
    };
    const pending = takePendingOpen();
    if (pending) open(pending);
    const on = (e: Event) => {
      const path = (e as CustomEvent<string>).detail;
      clearPendingOpen(path);
      open(path);
    };
    window.addEventListener(FILE_EVENT, on);
    return () => window.removeEventListener(FILE_EVENT, on);
  }, [topic]);

  const section = (dir: FolderDir, title: string, extra?: React.ReactNode) => {
    const list = lists[dir];
    return (
      <div className="fsec" data-dir={dir}>
        <div className="fsh">
          <h3>{title}</h3>
          <span className="age">{list ? list.length : ""}</span>
        </div>
        {extra}
        <ul className="rl">
          {(list ?? []).map((e) => (
            <Row key={e.path} topic={topic} e={e} now={now} onOpen={openDesktop} onPreview={(x) => void show(x)} />
          ))}
        </ul>
        {list && !list.length && <div className="swg">Empty</div>}
      </div>
    );
  };

  return (
    <div className="files" id="filesPanel">
      {section("outputs", "Outputs")}
      {section(
        "in",
        "In",
        <div
          className={`fdrop${drag ? " over" : ""}`}
          id="fileDrop"
          onDragOver={(e) => {
            e.preventDefault();
            setDrag(true);
          }}
          onDragLeave={() => setDrag(false)}
          onDrop={(e) => {
            e.preventDefault();
            setDrag(false);
            const files = Array.from(e.dataTransfer.files);
            if (files.length) void upload(files);
          }}
        >
          <span>{busy ? "Uploading" : "Drop files here"}</span>
          <Btn small data-act="pick-files" onClick={() => picker.current?.click()}>
            Choose files
          </Btn>
          <input
            ref={picker}
            id="filePick"
            type="file"
            multiple
            hidden
            onChange={(e) => {
              const files = Array.from(e.target.files ?? []);
              e.target.value = "";
              if (files.length) void upload(files);
            }}
          />
        </div>,
      )}
      {conflict.map((c) => (
        <div className="fconf" key={c.name}>
          <span>{c.name} exists</span>
          <LinkBtn data-act="replace" onClick={() => void replace(c)}>
            Replace
          </LinkBtn>
          <LinkBtn onClick={() => setConflict((x) => x.filter((y) => y.name !== c.name))}>Keep</LinkBtn>
        </div>
      ))}
      {note && <p className="note bad">{note}</p>}
      <details
        className="fwork"
        open={workOpen}
        onToggle={(e) => {
          const open = (e.currentTarget as HTMLDetailsElement).open;
          setWorkOpen(open);
          if (open && !lists.work) void load("work");
        }}
      >
        <summary>Work</summary>
        {workOpen && section("work", "")}
      </details>
      {preview && <PreviewModal topic={topic} preview={preview} onClose={() => setPreview(null)} />}
    </div>
  );
}
