import type { FormEvent, ReactNode } from "react";

export type SettingsCategory = "general" | "shortcuts" | "privacy" | "models";

interface SettingsViewProps {
  category: SettingsCategory;
  listening: boolean;
  extractorReady: boolean;
  shortcut: string;
  shortcutError: string;
  onCategoryChange: (category: SettingsCategory) => void;
  onClose: () => void;
  onToggleListening: () => void;
  onShortcutChange: (shortcut: string) => void;
  onShortcutSave: (event: FormEvent) => void;
}

const categories: Array<{
  id: SettingsCategory;
  label: string;
  description: string;
}> = [
  { id: "general", label: "General", description: "Runtime behavior" },
  { id: "shortcuts", label: "Shortcuts", description: "Global actions" },
  { id: "privacy", label: "Privacy", description: "Text handling" },
  { id: "models", label: "AI models", description: "Rewrite provider" },
];

function SettingRow({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <div className="setting-row">
      <div className="setting-copy">
        <h3>{title}</h3>
        <p>{description}</p>
      </div>
      <div className="setting-control">{children}</div>
    </div>
  );
}

export default function SettingsView({
  category,
  listening,
  extractorReady,
  shortcut,
  shortcutError,
  onCategoryChange,
  onClose,
  onToggleListening,
  onShortcutChange,
  onShortcutSave,
}: SettingsViewProps) {
  return (
    <div className="settings-view">
      <header className="settings-header">
        <div>
          <p className="eyebrow">Application preferences</p>
          <h1>Settings</h1>
        </div>
        <button className="button secondary settings-done" type="button" onClick={onClose}>
          Done
        </button>
      </header>

      <div className="settings-layout">
        <nav className="settings-index" aria-label="Settings categories">
          {categories.map((item) => (
            <button
              key={item.id}
              className={`settings-category${category === item.id ? " active" : ""}`}
              type="button"
              onClick={() => onCategoryChange(item.id)}
            >
              <strong>{item.label}</strong>
              <span>{item.description}</span>
            </button>
          ))}
        </nav>

        <div className="settings-panel" key={category}>
          {category === "general" && (
            <section aria-labelledby="general-settings-title">
              <div className="settings-section-heading">
                <p className="section-kicker">Runtime</p>
                <h2 id="general-settings-title">General</h2>
                <p>Control when Grammy observes editable text and how it behaves without a visible window.</p>
              </div>

              <div className="settings-rows">
                <SettingRow
                  title="Background listening"
                  description="Observe the focused editable field while Grammy is running."
                >
                  <button
                    className={`setting-switch${listening ? " on" : ""}`}
                    type="button"
                    role="switch"
                    aria-checked={listening}
                    aria-label="Background listening"
                    onClick={onToggleListening}
                  >
                    <span />
                  </button>
                </SettingRow>

                <SettingRow
                  title="Text extractor"
                  description="Current connection to the macOS Accessibility text source."
                >
                  <span className={`setting-state${extractorReady ? " ready" : ""}`}>
                    <span />
                    {extractorReady ? "Ready" : "Unavailable"}
                  </span>
                </SettingRow>

                <SettingRow
                  title="Keep running after close"
                  description="Closing the main window hides it while capture and shortcuts remain active."
                >
                  <span className="setting-value">Always on</span>
                </SettingRow>
              </div>
            </section>
          )}

          {category === "shortcuts" && (
            <section aria-labelledby="shortcut-settings-title">
              <div className="settings-section-heading">
                <p className="section-kicker">Keyboard</p>
                <h2 id="shortcut-settings-title">Shortcuts</h2>
                <p>Set the system-wide action Grammy can receive while another application is focused.</p>
              </div>

              <div className="settings-rows">
                <SettingRow
                  title="Request rewrite"
                  description="Triggers the primary rewrite action for the latest captured text."
                >
                  <form className="settings-shortcut-form" onSubmit={onShortcutSave}>
                    <div className="shortcut-row">
                      <input
                        aria-label="Rewrite shortcut"
                        value={shortcut}
                        onChange={(event) => onShortcutChange(event.target.value)}
                        spellCheck={false}
                        autoComplete="off"
                      />
                      <button className="button secondary" type="submit">Save</button>
                    </div>
                    <p className="field-message" role="alert">{shortcutError}</p>
                  </form>
                </SettingRow>
              </div>

              <p className="settings-note">
                Use Tauri shortcut syntax, for example <code>CommandOrControl+Shift+G</code>.
              </p>
            </section>
          )}

          {category === "privacy" && (
            <section aria-labelledby="privacy-settings-title">
              <div className="settings-section-heading">
                <p className="section-kicker">Text handling</p>
                <h2 id="privacy-settings-title">Privacy</h2>
                <p>These protections are enforced by the Rust extractor and cannot be relaxed from the UI.</p>
              </div>

              <div className="settings-rows">
                <SettingRow
                  title="Secure fields"
                  description="Password and secure-entry controls are excluded before their value is read."
                >
                  <span className="setting-value protected">Always ignored</span>
                </SettingRow>

                <SettingRow
                  title="Captured text storage"
                  description="The latest captured value is held only in process memory."
                >
                  <span className="setting-value">Memory only</span>
                </SettingRow>

                <SettingRow
                  title="Network access"
                  description="Captured text is not currently transmitted to an external service."
                >
                  <span className="setting-value">Disabled</span>
                </SettingRow>
              </div>
            </section>
          )}

          {category === "models" && (
            <section aria-labelledby="model-settings-title">
              <div className="settings-section-heading">
                <p className="section-kicker">Rewrite engine</p>
                <h2 id="model-settings-title">AI models</h2>
                <p>Provider credentials, model selection, and rewrite instructions will live here.</p>
              </div>

              <div className="model-empty-state">
                <span className="model-glyph">AI</span>
                <div>
                  <h3>No provider configured</h3>
                  <p>The current build captures text and rewrite intent locally. It does not send requests yet.</p>
                </div>
                <span className="coming-label">Next integration</span>
              </div>
            </section>
          )}
        </div>
      </div>
    </div>
  );
}
