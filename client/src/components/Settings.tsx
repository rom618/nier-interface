import { useEffect, useState } from "react";
import { serverLine } from "../logic/disk";
import { getUpdate, health, isDesktop, startUpdate } from "../api/client";
import type { UpdateStatus } from "../api/types";
import { type Glass, NOTIFY_AFTER, type TextSize } from "../logic/prefs";
import { setModal, setPref, setTheme, showSort } from "../store/actions";
import { useStore } from "../store/store";

function Seg<T extends string>({ id, value, options, onPick }: { id: string; value: T; options: [T, string][]; onPick: (v: T) => void }) {
  return (
    <div className="seg" id={id} role="group">
      {options.map(([v, label]) => (
        <button key={v} data-v={v} aria-pressed={value === v} onClick={() => onPick(v)}>
          {label}
        </button>
      ))}
    </div>
  );
}

function Row({ title, hint, children }: { title: string; hint?: string; children: React.ReactNode }) {
  return (
    <div className="setrow">
      <div className="setl">
        <b>{title}</b>
        {hint && <span>{hint}</span>}
      </div>
      <div className="setc">{children}</div>
    </div>
  );
}

export function updateLine(st: UpdateStatus): string | null {
  const s = st.state;
  if (!s || (s.state !== "failed" && s.state !== "rolled_back")) return null;
  return `${s.state === "rolled_back" ? "Update rolled back" : "Update failed"}: ${s.error ?? s.step}`;
}

export function claudeLine(st: UpdateStatus): string | null {
  if (!st.claude_newer || !st.claude_version) return null;
  return `Claude Code ${st.claude_version} is newer than the version this Nier was checked with (${st.checked_with}). Forms may look different until Nier updates.`;
}

function UpdateRow() {
  const [st, setSt] = useState<UpdateStatus | null>(null);
  const [starting, setStarting] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const running = starting || st?.state?.state === "running";
  const load = () =>
    getUpdate()
      .then(setSt)
      .catch(() => {});
  useEffect(() => {
    load();
  }, []);
  useEffect(() => {
    if (!running) return;
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  }, [running]);
  if (!st?.enabled) return null;
  const go = async () => {
    setStarting(true);
    setErr(null);
    try {
      await startUpdate();
      await load();
    } catch (e) {
      setErr(e instanceof Error ? e.message : "could not start the update");
    } finally {
      setStarting(false);
    }
  };
  const line = [err ?? updateLine(st), claudeLine(st)].filter(Boolean).join(" ") || null;
  return (
    <Row title={`Version ${st.current}`} hint={line ?? undefined}>
      {(st.available || running) && (
        <button className="btn" id="updateBtn" disabled={running} onClick={go}>
          {running ? "Updating..." : `Update to ${st.latest}`}
        </button>
      )}
    </Row>
  );
}

export function Settings() {
  const theme = useStore((s) => s.theme);
  const prefs = useStore((s) => s.prefs);
  const readOnly = useStore((s) => s.readOnly);
  const [server, setServer] = useState<string>("checking");
  useEffect(() => {
    health()
      .then((h) => setServer(serverLine(h)))
      .catch(() => setServer("not reachable"));
  }, []);
  const desktop = isDesktop();

  return (
    <section className="view page" id="v-settings">
      <div className="pin">
        <div className="phead">
          <h2>Settings</h2>
        </div>

        <h3 className="seth">Appearance</h3>
        <Row title="Theme" hint="Auto follows your system">
          <Seg
            id="setTheme"
            value={theme}
            options={[
              ["light", "Light"],
              ["auto", "Auto"],
              ["dark", "Dark"],
            ]}
            onPick={setTheme}
          />
        </Row>
        <Row title="Transparency" hint={desktop ? "Lets your desktop show through the window" : "Only in the desktop app"}>
          <Seg<Glass>
            id="setGlass"
            value={prefs.glass}
            options={[
              ["off", "Off"],
              ["light", "Light"],
              ["medium", "Medium"],
              ["strong", "Strong"],
            ]}
            onPick={(v) => setPref("glass", v)}
          />
        </Row>
        {desktop && prefs.glass !== "off" && (
          <Row title="Blur behind" hint="Frosted or clear view of what is behind the window">
            <Seg
              id="setBlur"
              value={prefs.blur ? "on" : "off"}
              options={[
                ["on", "Frosted"],
                ["off", "Clear"],
              ]}
              onPick={(v) => setPref("blur", v === "on")}
            />
          </Row>
        )}
        <Row title="Text size">
          <Seg<TextSize>
            id="setText"
            value={prefs.textSize}
            options={[
              ["small", "Small"],
              ["default", "Default"],
              ["large", "Large"],
            ]}
            onPick={(v) => setPref("textSize", v)}
          />
        </Row>

        <h3 className="seth">Conversation</h3>
        <Row title="Command details" hint="Open the list of commands an agent ran, with their output">
          <Seg
            id="setDetail"
            value={prefs.detailOpen ? "open" : "folded"}
            options={[
              ["folded", "Folded"],
              ["open", "Open"],
            ]}
            onPick={(v) => setPref("detailOpen", v === "open")}
          />
        </Row>

        {desktop && !readOnly && (
          <>
            <h3 className="seth">Notifications</h3>
            <Row title="Desktop notifications" hint="When a topic needs you or a reply stays unread; a click opens the topic. Never for the topic you are looking at">
              <Seg
                id="setNotify"
                value={prefs.notify ? "on" : "off"}
                options={[
                  ["on", "On"],
                  ["off", "Off"],
                ]}
                onPick={(v) => setPref("notify", v === "on")}
              />
            </Row>
            {prefs.notify && (
              <Row title="Unread reply" hint="Tell me when a reply has waited this long">
                <Seg
                  id="setNotifyAfter"
                  value={String(prefs.notifyAfter)}
                  options={NOTIFY_AFTER.map((m) => [String(m), `${m} min`])}
                  onPick={(v) => setPref("notifyAfter", Number(v) as (typeof NOTIFY_AFTER)[number])}
                />
              </Row>
            )}
          </>
        )}

        <h3 className="seth">Tools</h3>
        <Row title="Keyboard shortcuts">
          <button className="btn" id="helpBtn" onClick={() => setModal("help")}>
            Show
          </button>
        </Row>
        {!readOnly && (
        <Row title="Sort folders" hint="Review proposals to file old folders and sessions into topics">
          <button className="btn" id="sortBtn" onClick={showSort}>
            Open
          </button>
        </Row>
        )}

        <h3 className="seth">About</h3>
        <Row title="Nier" hint={`${desktop ? "Desktop app" : "Web"} 0.1.0`}>
          <span className="setv" id="setServer">
            Server {server}
          </span>
        </Row>
        {!readOnly && <UpdateRow />}
      </div>
    </section>
  );
}
