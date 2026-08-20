import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import SettingsView from "./SettingsView";
import type { SettingsCategory } from "./SettingsView";

interface TextSnapshot {
  pid: number;
  application: string;
  role: string;
  text: string;
}

interface RewriteSnapshot {
  requestId: number;
  application: string;
  modelId: string;
  modelName: string;
  input: string;
  output: string;
}

interface AppSnapshot {
  listening: boolean;
  extractorReady: boolean;
  status: string;
  latestText: TextSnapshot | null;
  shortcut: string;
  shortcutHits: number;
  eventCount: number;
  rewriteInProgress: boolean;
  latestRewrite: RewriteSnapshot | null;
  rewriteError: string | null;
  systemPrompt: string;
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
  rewriteInProgress: false,
  latestRewrite: null,
  rewriteError: null,
  systemPrompt: "Edit text lightly by fixing punctuation and grammar mistakes. Do not change the meaning or tone. Return only the edited text.",
};

function plural(count: number, singular: string): string {
  return `${count} ${singular}${count === 1 ? "" : "s"}`;
}

export default function App() {
  const [view, setView] = useState<"live" | "settings">("live");
  const [settingsCategory, setSettingsCategory] = useState<SettingsCategory>("general");
  const [state, setState] = useState(previewState);
  const [activities, setActivities] = useState<ActivityEntry[]>([]);
  const [shortcut, setShortcut] = useState(previewState.shortcut);
  const [shortcutError, setShortcutError] = useState("");
  const [systemPrompt, setSystemPrompt] = useState(previewState.systemPrompt);
  const [systemPromptError, setSystemPromptError] = useState("");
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

    if (next.latestRewrite?.requestId !== previous.latestRewrite?.requestId && next.latestRewrite) {
      addActivity(
        "Light edit ready",
        `${next.latestRewrite.modelName} · ${plural(next.latestRewrite.output.length, "character")}`,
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
          setSystemPrompt(initial.systemPrompt);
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

  useEffect(() => {
    function handleKeyDown(event: KeyboardEvent) {
      if (event.metaKey && event.key === ",") {
        event.preventDefault();
        setSettingsCategory("general");
        setView("settings");
      } else if (event.key === "Escape" && view === "settings") {
        setView("live");
      }
    }

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [view]);

  function openSettings(category: SettingsCategory = "general") {
    setSettingsCategory(category);
    setView("settings");
  }

  async function saveSystemPrompt(event: FormEvent) {
    event.preventDefault();
    setSystemPromptError("");
    if (!isTauri) {
      applySnapshot({ ...stateRef.current, systemPrompt });
      addActivity("System prompt updated", "Settings");
      return;
    }
    try {
      const next = await invoke<AppSnapshot>("set_system_prompt", { systemPrompt });
      applySnapshot(next);
      setSystemPrompt(next.systemPrompt);
      addActivity("System prompt updated", "Settings");
    } catch (error) {
      setSystemPromptError(String(error));
    }
  }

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
        status: "Light edit ready for Preview",
        rewriteInProgress: false,
        rewriteError: null,
        latestRewrite: {
          requestId: stateRef.current.shortcutHits + 1,
          application: "Preview",
          modelId: "qwen3-1.7b-q4-k-m",
          modelName: "Qwen3 1.7B",
          input: stateRef.current.latestText?.text ?? "",
          output: "Start typing in another application. The focused editable text will appear here.",
        },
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
          <button
            className={`nav-item${view === "live" ? " active" : ""}`}
            type="button"
            onClick={() => setView("live")}
          >
            <span className="nav-dot" />
            Live text
          </button>
          <button className="nav-item" type="button" disabled>
            Rewrites
            <span className="soon">soon</span>
          </button>
          <button
            className={`nav-item settings-nav-item${view === "settings" ? " active" : ""}`}
            type="button"
            onClick={() => openSettings()}
          >
            <svg className="settings-icon" viewBox="0 0 20 20" aria-hidden="true">
              <path d="M8.7 2.5h2.6l.5 1.9c.4.2.8.4 1.2.7l1.9-.6 1.3 2.3-1.4 1.3c0 .3.1.6.1.9s0 .6-.1.9l1.4 1.3-1.3 2.3-1.9-.6c-.4.3-.8.5-1.2.7l-.5 1.9H8.7l-.5-1.9c-.4-.2-.8-.4-1.2-.7l-1.9.6-1.3-2.3 1.4-1.3A5.7 5.7 0 0 1 5.1 9c0-.3 0-.6.1-.9L3.8 6.8l1.3-2.3 1.9.6c.4-.3.8-.5 1.2-.7l.5-1.9Z" />
              <circle cx="10" cy="9" r="2.4" />
            </svg>
            Settings
            <span className="nav-shortcut">⌘,</span>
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

      <main className={`workspace${view === "settings" ? " settings-workspace" : ""}`}>
        {view === "live" ? (
          <div className="workspace-view live-view">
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

              <button
                className="shortcut-summary"
                type="button"
                onClick={() => openSettings("shortcuts")}
              >
                <span>Global shortcut</span>
                <code>{state.shortcut}</code>
                <small>Change in Settings</small>
              </button>

          <button
            className="button primary"
            type="button"
            onClick={() => void requestRewrite()}
            disabled={state.rewriteInProgress}
          >
            {state.rewriteInProgress ? "Light editing…" : "Request rewrite"}
            <span aria-hidden="true">↗</span>
          </button>
            </section>

            {(state.rewriteInProgress || state.latestRewrite || state.rewriteError) && (
              <section className="rewrite-result-section" aria-labelledby="rewrite-result-title" aria-live="polite">
                <div className="section-heading rewrite-result-heading">
                  <div>
                    <p className="section-kicker">Grammar agent</p>
                    <h2 id="rewrite-result-title">
                      {state.rewriteInProgress ? "Creating a light edit" : state.rewriteError ? "Rewrite unavailable" : "Suggested text"}
                    </h2>
                  </div>
                  {state.latestRewrite && !state.rewriteInProgress && !state.rewriteError && (
                    <div className="capture-meta">
                      <span>{state.latestRewrite.modelName}</span>
                      <span className="meta-divider" />
                      <span>{state.latestRewrite.application}</span>
                    </div>
                  )}
                </div>

                {state.rewriteInProgress ? (
                  <div className="rewrite-pending">
                    <span />
                    The selected model is processing the captured snapshot locally.
                  </div>
                ) : state.rewriteError ? (
                  <div className="rewrite-error" role="alert">{state.rewriteError}</div>
                ) : (
                  <div className="rewrite-output">{state.latestRewrite?.output}</div>
                )}
              </section>
            )}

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
          </div>
        ) : (
          <SettingsView
            category={settingsCategory}
            listening={state.listening}
            extractorReady={state.extractorReady}
            shortcut={shortcut}
            shortcutError={shortcutError}
            systemPrompt={systemPrompt}
            systemPromptError={systemPromptError}
            onCategoryChange={setSettingsCategory}
            onClose={() => setView("live")}
            onToggleListening={() => void toggleListening()}
            onShortcutChange={setShortcut}
            onShortcutSave={(event) => void saveShortcut(event)}
            onSystemPromptChange={setSystemPrompt}
            onSystemPromptSave={(event) => void saveSystemPrompt(event)}
          />
        )}
      </main>
    </div>
  );
}
