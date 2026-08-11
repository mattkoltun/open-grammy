import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface TextSnapshot {
  pid: number;
  application: string;
  role: string;
  text: string;
}

interface AppSnapshot {
  listening: boolean;
  extractorReady: boolean;
  status: string;
  latestText: TextSnapshot | null;
  shortcut: string;
  shortcutHits: number;
  eventCount: number;
}

interface ActivityEntry {
  id: number;
  title: string;
  detail: string;
}

const isTauri = "__TAURI_INTERNALS__" in window;

const previewState: AppSnapshot = {
  listening: true,
  extractorReady: true,
  status: "Listening for editable text",
  latestText: {
    pid: 1482,
    application: "Preview",
    role: "AXTextArea",
    text: "Start typing in another application. The focused editable text will appear here.",
  },
  shortcut: "CommandOrControl+Shift+G",
  shortcutHits: 0,
  eventCount: 1,
};

function plural(count: number, singular: string): string {
  return `${count} ${singular}${count === 1 ? "" : "s"}`;
}

export default function App() {
  const [state, setState] = useState(previewState);
  const [activities, setActivities] = useState<ActivityEntry[]>([]);
  const [shortcut, setShortcut] = useState(previewState.shortcut);
  const [shortcutError, setShortcutError] = useState("");
  const stateRef = useRef(previewState);
  const activityId = useRef(0);
  const previewLogged = useRef(false);

  const addActivity = useCallback((title: string, detail: string) => {
    setActivities((current) => [
      { id: ++activityId.current, title, detail },
      ...current,
    ].slice(0, 5));
  }, []);

  const applySnapshot = useCallback((next: AppSnapshot) => {
    const previous = stateRef.current;
    stateRef.current = next;
    setState(next);
    setShortcut(next.shortcut);

    if (next.eventCount > previous.eventCount && next.latestText) {
      addActivity(
        `Captured from ${next.latestText.application}`,
        plural(next.latestText.text.length, "character"),
      );
    }

    if (next.shortcutHits > previous.shortcutHits) {
      addActivity(
        "Rewrite requested",
        next.latestText?.application ?? "No text captured yet",
      );
    }
  }, [addActivity]);

  useEffect(() => {
    let disposed = false;
    let stopListening: (() => void) | undefined;

    async function connect() {
      if (!isTauri) {
        if (!previewLogged.current) {
          previewLogged.current = true;
          addActivity("Preview mode", "Run npm run dev for the live extractor");
        }
        return;
      }

      const unlisten = await listen<AppSnapshot>("app-state", ({ payload }) => {
        if (!disposed) {
          applySnapshot(payload);
        }
      });
      if (disposed) {
        unlisten();
        return;
      }
      stopListening = unlisten;

      try {
        const initial = await invoke<AppSnapshot>("get_app_state");
        if (!disposed) {
          stateRef.current = initial;
          setState(initial);
          setShortcut(initial.shortcut);
        }
      } catch (error) {
        if (!disposed) {
          applySnapshot({
            ...stateRef.current,
            extractorReady: false,
            status: String(error),
          });
        }
      }
    }

    void connect();
    return () => {
      disposed = true;
      stopListening?.();
    };
  }, [addActivity, applySnapshot]);

  async function toggleListening() {
    const enabled = !stateRef.current.listening;
    if (!isTauri) {
      applySnapshot({
        ...stateRef.current,
        listening: enabled,
        status: enabled ? "Listening resumed" : "Listening paused",
      });
      return;
    }

    try {
      applySnapshot(await invoke<AppSnapshot>("set_listening", { enabled }));
    } catch (error) {
      applySnapshot({ ...stateRef.current, status: String(error) });
    }
  }

  async function saveShortcut(event: FormEvent) {
    event.preventDefault();
    setShortcutError("");

    if (!isTauri) {
      applySnapshot({ ...stateRef.current, shortcut });
      addActivity("Shortcut updated", shortcut);
      return;
    }

    try {
      const next = await invoke<AppSnapshot>("set_global_shortcut", { shortcut });
      applySnapshot(next);
      addActivity("Shortcut updated", next.shortcut);
    } catch (error) {
      setShortcutError(String(error));
    }
  }

  async function requestRewrite() {
    if (!isTauri) {
      applySnapshot({
        ...stateRef.current,
        shortcutHits: stateRef.current.shortcutHits + 1,
        status: "Rewrite requested for the captured text",
      });
      return;
    }

    try {
      applySnapshot(await invoke<AppSnapshot>("trigger_primary_action"));
    } catch (error) {
      applySnapshot({ ...stateRef.current, status: String(error) });
    }
  }

  const active = state.listening && state.extractorReady;
  const latest = state.latestText;

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand" aria-label="Grammy">
          <span className="brand-mark">g</span>
          <span>grammy</span>
        </div>

        <nav className="navigation" aria-label="Workspace">
          <button className="nav-item active" type="button">
            <span className="nav-dot" />
            Live text
          </button>
          <button className="nav-item" type="button" disabled>
            Rewrites
            <span className="soon">soon</span>
          </button>
        </nav>

        <div className="sidebar-status">
          <div className="status-heading">
            <span className={`status-indicator${active ? " active" : ""}`} />
            <span>
              {!state.extractorReady
                ? "Needs attention"
                : state.listening
                  ? "Listening"
                  : "Paused"}
            </span>
          </div>
          <p>{state.status}</p>
        </div>
      </aside>

      <main className="workspace">
        <header className="topbar">
          <div>
            <p className="eyebrow">Desktop text context</p>
            <h1>Live text</h1>
          </div>
          <button
            className={`listening-toggle${state.listening ? "" : " paused"}`}
            type="button"
            aria-pressed={state.listening}
            onClick={() => void toggleListening()}
          >
            <span className="pulse-wrap"><span className="pulse" /></span>
            <span>{state.listening ? "Listening" : "Paused"}</span>
          </button>
        </header>

        <section className="capture-section" aria-labelledby="capture-title">
          <div className="section-heading">
            <div>
              <p className="section-kicker">Focused editor</p>
              <h2 id="capture-title">{latest?.application ?? "Waiting for text"}</h2>
            </div>
            <div className="capture-meta">
              <span>{latest?.role ?? "No field"}</span>
              <span className="meta-divider" />
              <span>{plural(state.eventCount, "capture")}</span>
            </div>
          </div>

          <div
            key={state.eventCount}
            className={`captured-text${latest?.text ? " text-arrived" : " empty"}`}
            aria-live="polite"
          >
            {latest?.text || "Focus an editable field in another application and begin typing."}
          </div>
        </section>

        <section className="control-section" aria-label="Rewrite control">
          <div className="control-copy">
            <p className="section-kicker">Primary action</p>
            <h2>Rewrite captured text</h2>
            <p>The Rust backend registers this shortcut globally, so it works while Grammy is in the background.</p>
          </div>

          <form className="shortcut-form" onSubmit={(event) => void saveShortcut(event)}>
            <label htmlFor="shortcut-input">Global shortcut</label>
            <div className="shortcut-row">
              <input
                id="shortcut-input"
                value={shortcut}
                onChange={(event) => setShortcut(event.target.value)}
                spellCheck={false}
                autoComplete="off"
              />
              <button className="button secondary" type="submit">Save</button>
            </div>
            <p className="field-message" role="alert">{shortcutError}</p>
          </form>

          <button className="button primary" type="button" onClick={() => void requestRewrite()}>
            Request rewrite
            <span aria-hidden="true">↗</span>
          </button>
        </section>

        <section className="activity-section" aria-labelledby="activity-title">
          <div className="activity-heading">
            <h2 id="activity-title">Activity</h2>
            <span>{plural(state.shortcutHits, "request")}</span>
          </div>
          <ol className="activity-list">
            {activities.length === 0 ? (
              <li className="activity-empty">New captures and shortcut actions will appear here.</li>
            ) : activities.map((activity) => (
              <li className="activity-item" key={activity.id}>
                <span className="activity-marker" />
                <div>
                  <strong>{activity.title}</strong>
                  <span>{activity.detail}</span>
                </div>
              </li>
            ))}
          </ol>
        </section>
      </main>
    </div>
  );
}
