import { useEffect, useState } from "react";
import { health, isDesktop } from "../api/client";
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

export function Settings() {
  const theme = useStore((s) => s.theme);
  const prefs = useStore((s) => s.prefs);
  const readOnly = useStore((s) => s.readOnly);
  const [server, setServer] = useState<string>("checking");
  useEffect(() => {
    health()
      .then((h) => setServer(h.ok ? `running, ${h.workers} agent${h.workers === 1 ? "" : "s"} live` : "not healthy"))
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
      </div>
    </section>
  );
}
