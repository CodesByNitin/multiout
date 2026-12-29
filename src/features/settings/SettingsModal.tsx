import { useState } from "react";
import { X } from "lucide-react";
import { RangeSlider, ToggleSwitch } from "../../components/primitives";
import type { AppConfig, CaptureMode, EngineSettings, ThemeMode } from "../../types/audio";

interface SettingsModalProps {
  config: AppConfig;
  appVersion: string;
  osBuild: number;
  captureMode: CaptureMode | null;
  onThemeChange: (theme: ThemeMode) => void;
  onSavePreferences: (params: {
    startWithWindows: boolean;
    minimizeToTray: boolean;
    resumeLastSession: boolean;
    toggleShortcut: string | null;
    muteShortcut: string | null;
    engine: EngineSettings;
  }) => Promise<void>;
  onClose: () => void;
}

export function SettingsModal({
  config,
  appVersion,
  osBuild,
  captureMode,
  onThemeChange,
  onSavePreferences,
  onClose,
}: SettingsModalProps) {
  const [startWithWindows, setStartWithWindows] = useState(config.startWithWindows);
  const [minimizeToTray, setMinimizeToTray] = useState(config.minimizeToTray);
  const [resumeLastSession, setResumeLastSession] = useState(config.resumeLastSession);
  const [toggleShortcut, setToggleShortcut] = useState(config.toggleShortcut ?? "");
  const [muteShortcut, setMuteShortcut] = useState(config.muteShortcut ?? "");
  const [engine, setEngine] = useState<EngineSettings>({ ...config.engine });
  const [saving, setSaving] = useState(false);

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSavePreferences({
        startWithWindows,
        minimizeToTray,
        resumeLastSession,
        toggleShortcut: toggleShortcut.trim() || null,
        muteShortcut: muteShortcut.trim() || null,
        engine,
      });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-3 bg-black/50"
      onClick={onClose}
    >
      <div
        className="w-full max-w-md max-h-[88vh] flex flex-col rounded-xl bg-surface border border-border-strong shadow-2xl overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between px-4 py-3 border-b border-border">
          <h2 className="text-[14px] font-semibold text-fg">Settings</h2>
          <button
            type="button"
            aria-label="Close settings"
            onClick={onClose}
            className="p-1 rounded-md text-fg-subtle hover:text-fg hover:bg-surface-hover"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="flex-1 overflow-y-auto mo-scroll px-4 py-3 space-y-4">
          {/* Theme */}
          <section>
            <h3 className="text-[11px] font-semibold uppercase tracking-wider text-fg-subtle mb-2">
              Appearance
            </h3>
            <div className="grid grid-cols-3 gap-1.5 rounded-lg bg-bg p-1 border border-border">
              {(["dark", "light", "system"] as ThemeMode[]).map((mode) => (
                <button
                  key={mode}
                  type="button"
                  onClick={() => onThemeChange(mode)}
                  className={`py-1.5 rounded-md text-[12px] font-medium capitalize transition-colors ${
                    config.theme === mode
                      ? "bg-surface text-fg border border-border-strong shadow-sm"
                      : "text-fg-muted hover:text-fg"
                  }`}
                >
                  {mode}
                </button>
              ))}
            </div>
          </section>

          {/* Audio Engine */}
          <section className="border-t border-border pt-3">
            <h3 className="text-[11px] font-semibold uppercase tracking-wider text-fg-subtle mb-2">
              Audio Engine
            </h3>
            <div className="space-y-1">
              <div className="pb-2">
                <div className="flex justify-between text-[12px] mb-1">
                  <span className="text-fg font-medium">Base buffer cushion</span>
                  <span className="text-fg-muted tabular-nums">{engine.baseCushionMs} ms</span>
                </div>
                <RangeSlider
                  value={engine.baseCushionMs}
                  min={20}
                  max={200}
                  step={5}
                  ariaLabel="Base buffer cushion milliseconds"
                  onChange={(v) => setEngine((prev) => ({ ...prev, baseCushionMs: Math.round(v) }))}
                />
                <p className="text-[10px] text-fg-subtle mt-1">
                  Higher values increase stability on Bluetooth speakers; lower values reduce latency.
                </p>
              </div>

              <ToggleSwitch
                checked={engine.preferProcessLoopback}
                onChange={(v) => setEngine((prev) => ({ ...prev, preferProcessLoopback: v }))}
                label="Pre-volume process loopback"
                description="Captures before Windows master volume and excludes MultiOut to prevent feedback loops (Win10 20348+ / Win11)."
              />
              <ToggleSwitch
                checked={engine.fallbackMakeupGain}
                onChange={(v) => setEngine((prev) => ({ ...prev, fallbackMakeupGain: v }))}
                label="Fallback master-volume compensation"
                description="Only used when falling back to legacy endpoint loopback capture."
              />
              <ToggleSwitch
                checked={engine.driftCorrectionEnabled}
                onChange={(v) => setEngine((prev) => ({ ...prev, driftCorrectionEnabled: v }))}
                label="Adaptive clock-drift correction"
                description="Smoothly matches mismatched device hardware clocks via fractional resampling."
              />
              <ToggleSwitch
                checked={engine.autoReconnect}
                onChange={(v) => setEngine((prev) => ({ ...prev, autoReconnect: v }))}
                label="Auto-reconnect devices"
                description="Automatically resumes outputs after Bluetooth reconnects or USB hot-plugging."
              />
              <ToggleSwitch
                checked={engine.showMeters}
                onChange={(v) => setEngine((prev) => ({ ...prev, showMeters: v }))}
                label="Live level meters"
                description="Shows subtle activity bars while mirroring and the window is visible."
              />
            </div>
          </section>

          {/* Desktop & Shortcuts */}
          <section className="border-t border-border pt-3">
            <h3 className="text-[11px] font-semibold uppercase tracking-wider text-fg-subtle mb-2">
              System & Shortcuts
            </h3>
            <div className="space-y-1">
              <ToggleSwitch
                checked={minimizeToTray}
                onChange={setMinimizeToTray}
                label="Minimize to system tray"
                description="Keep audio mirroring running when closing the window."
              />
              <ToggleSwitch
                checked={startWithWindows}
                onChange={setStartWithWindows}
                label="Start with Windows"
                description="Launch MultiOut automatically after signing in."
              />
              <ToggleSwitch
                checked={resumeLastSession}
                onChange={setResumeLastSession}
                label="Remember last session"
                description="Resume mirroring automatically on launch if it was active when closed."
              />

              <div className="grid grid-cols-2 gap-2.5 pt-2">
                <label className="block">
                  <span className="block text-[11px] font-medium text-fg-muted mb-1">
                    Toggle shortcut
                  </span>
                  <input
                    type="text"
                    value={toggleShortcut}
                    onChange={(e) => setToggleShortcut(e.target.value)}
                    placeholder="Ctrl+Alt+M"
                    className="w-full rounded-lg border border-border-strong bg-bg px-2 py-1.5 text-[11px] font-mono text-fg focus:outline-none focus:border-accent"
                  />
                </label>
                <label className="block">
                  <span className="block text-[11px] font-medium text-fg-muted mb-1">
                    Mute all shortcut
                  </span>
                  <input
                    type="text"
                    value={muteShortcut}
                    onChange={(e) => setMuteShortcut(e.target.value)}
                    placeholder="Ctrl+Alt+Shift+M"
                    className="w-full rounded-lg border border-border-strong bg-bg px-2 py-1.5 text-[11px] font-mono text-fg focus:outline-none focus:border-accent"
                  />
                </label>
              </div>
            </div>
          </section>

          {/* Diagnostics & Info */}
          <section className="border-t border-border pt-3 text-[11px] text-fg-subtle space-y-1">
            <div className="flex justify-between">
              <span>MultiOut version</span>
              <span className="text-fg-muted font-mono">v{appVersion}</span>
            </div>
            <div className="flex justify-between">
              <span>Windows build</span>
              <span className="text-fg-muted font-mono">{osBuild || "Unknown"}</span>
            </div>
            <div className="flex justify-between">
              <span>Capture mode</span>
              <span className="text-fg-muted">
                {captureMode === "process_loopback_exclude_self"
                  ? "Process Loopback (Pre-volume)"
                  : captureMode === "endpoint_loopback_fallback"
                    ? "Endpoint Loopback (Fallback)"
                    : "Idle"}
              </span>
            </div>
          </section>
        </div>

        <div className="flex justify-end gap-2 px-4 py-3 border-t border-border bg-bg/50">
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1.5 rounded-lg border border-border-strong text-[12px] font-medium text-fg-muted hover:text-fg hover:bg-surface-hover"
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={saving}
            onClick={handleSave}
            className="px-3.5 py-1.5 rounded-lg bg-accent hover:bg-accent-hover disabled:opacity-50 text-white text-[12px] font-medium"
          >
            {saving ? "Saving..." : "Save changes"}
          </button>
        </div>
      </div>
    </div>
  );
}
