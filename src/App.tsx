import { useState } from "react";
import {
  AlertCircle,
  Bookmark,
  Moon,
  Play,
  RefreshCw,
  Settings,
  Square,
  Sun,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { DeviceIcon, MultiOutLogo, RangeSlider } from "./components/primitives";
import { DeviceCard } from "./features/devices/DeviceCard";
import { ProfilesPopover } from "./features/mixer/ProfilesPopover";
import { SettingsModal } from "./features/settings/SettingsModal";
import { useMultiOut } from "./hooks/useMultiOut";

export default function App() {
  const {
    state,
    getDeviceConfig,
    refreshDevices,
    startMirroring,
    stopMirroring,
    setDeviceSelected,
    setDeviceVolume,
    setDeviceMuted,
    setDeviceBalance,
    setDeviceDelay,
    setMasterVolume,
    setMasterMuted,
    setTheme,
    savePreferences,
    saveProfile,
    loadProfile,
    deleteProfile,
    clearError,
  } = useMultiOut();

  const [showSettings, setShowSettings] = useState(false);
  const [showProfiles, setShowProfiles] = useState(false);

  const isMirroring = state.status === "running";
  const isBusy = state.status === "starting" || state.status === "stopping";
  const defaultDevice = state.devices.find((d) => d.id === state.defaultDeviceId) ?? null;
  const secondaryDevices = state.devices.filter((d) => d.id !== state.defaultDeviceId);
  const selectedSecondaryCount = secondaryDevices.filter(
    (d) => getDeviceConfig(d.id).selected,
  ).length;
  const showMeters = state.config?.engine.showMeters ?? true;
  const isDark = state.config?.theme !== "light";

  const statusBadge = (() => {
    switch (state.status) {
      case "running":
        return { label: "Mirroring", dot: "bg-success", text: "text-success" };
      case "starting":
        return { label: "Starting", dot: "bg-accent animate-pulse", text: "text-accent" };
      case "stopping":
        return { label: "Stopping", dot: "bg-warning", text: "text-warning" };
      case "error":
        return { label: "Error", dot: "bg-danger", text: "text-danger" };
      default:
        return { label: "Idle", dot: "bg-fg-subtle", text: "text-fg-muted" };
    }
  })();

  if (!state.ready || !state.config) {
    return (
      <div className="h-full flex items-center justify-center bg-bg text-fg-muted text-[13px]">
        {state.error ? (
          <div className="max-w-xs text-center space-y-2 p-4">
            <AlertCircle className="w-6 h-6 text-danger mx-auto" />
            <p className="text-danger">{state.error}</p>
          </div>
        ) : (
          "Loading audio devices..."
        )}
      </div>
    );
  }

  return (
    <div className="h-full flex flex-col bg-bg text-fg select-none">
      {/* Compact Header */}
      <header className="shrink-0 h-[52px] px-3.5 flex items-center justify-between border-b border-border bg-surface/60 backdrop-blur">
        <div className="flex items-center gap-2.5 min-w-0">
          <MultiOutLogo className="w-7 h-7 shrink-0" />
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <h1 className="text-[14px] font-semibold tracking-tight text-fg leading-none">
                MultiOut
              </h1>
              <span
                className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded-full text-[10px] font-medium bg-bg border border-border ${statusBadge.text}`}
              >
                <span className={`w-1.5 h-1.5 rounded-full ${statusBadge.dot}`} />
                {statusBadge.label}
              </span>
            </div>
          </div>
        </div>

        <div className="flex items-center gap-1">
          <button
            type="button"
            aria-label="Output profiles"
            onClick={() => setShowProfiles((v) => !v)}
            className={`p-1.5 rounded-lg border transition-colors ${
              showProfiles
                ? "bg-accent-soft border-accent/40 text-accent"
                : "border-transparent text-fg-muted hover:text-fg hover:bg-surface-hover"
            }`}
            title="Saved profiles"
          >
            <Bookmark className="w-4 h-4" />
          </button>
          <button
            type="button"
            aria-label="Refresh devices"
            onClick={() => void refreshDevices()}
            className="p-1.5 rounded-lg text-fg-muted hover:text-fg hover:bg-surface-hover transition-colors"
            title="Refresh audio devices"
          >
            <RefreshCw className="w-4 h-4" />
          </button>
          <button
            type="button"
            aria-label={isDark ? "Switch to light theme" : "Switch to dark theme"}
            onClick={() => setTheme(isDark ? "light" : "dark")}
            className="p-1.5 rounded-lg text-fg-muted hover:text-fg hover:bg-surface-hover transition-colors"
            title={isDark ? "Light theme" : "Dark theme"}
          >
            {isDark ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
          </button>
          <button
            type="button"
            aria-label="Settings"
            onClick={() => setShowSettings(true)}
            className="p-1.5 rounded-lg text-fg-muted hover:text-fg hover:bg-surface-hover transition-colors"
            title="Settings"
          >
            <Settings className="w-4 h-4" />
          </button>
        </div>
      </header>

      {/* Main Content */}
      <main className="flex-1 min-h-0 flex flex-col px-3.5 py-3 gap-2.5 overflow-hidden">
        {/* Error / Warning banner */}
        {(state.error || state.warning) && (
          <div
            className={`shrink-0 flex items-start gap-2 rounded-lg border px-2.5 py-2 text-[11px] leading-snug ${
              state.error
                ? "bg-danger/10 border-danger/30 text-danger"
                : "bg-warning/10 border-warning/30 text-warning"
            }`}
          >
            <AlertCircle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
            <span className="flex-1 break-words">{state.error ?? state.warning}</span>
            {state.error && (
              <button
                type="button"
                aria-label="Dismiss error"
                onClick={clearError}
                className="p-0.5 rounded hover:bg-black/10"
              >
                <X className="w-3 h-3" />
              </button>
            )}
          </div>
        )}

        {/* Primary (Default Windows Output) Card */}
        {defaultDevice && (
          <section className="shrink-0 rounded-xl border border-border bg-surface/65 overflow-hidden">
            <div className="px-3 py-2.5 flex items-center gap-2.5">
              <div className="w-8 h-8 shrink-0 rounded-lg bg-bg border border-border flex items-center justify-center text-fg-muted">
                <DeviceIcon
                  type={defaultDevice.deviceType}
                  isBluetooth={defaultDevice.isBluetooth}
                  className="w-4 h-4"
                />
              </div>
              <div className="flex-1 min-w-0">
                <div className="flex items-center gap-1.5 min-w-0">
                  <span className="text-[12px] font-medium text-fg truncate">
                    {defaultDevice.name}
                  </span>
                  <span className="shrink-0 text-[10px] font-medium px-1.5 py-0.5 rounded bg-bg border border-border-strong text-fg-muted">
                    Primary
                  </span>
                </div>
                <p className="text-[10px] text-fg-subtle mt-0.5 truncate">
                  Default Windows output · played directly, mirrored to outputs below
                </p>
              </div>
              {isMirroring && state.captureMode && (
                <span className="shrink-0 text-[10px] px-1.5 py-0.5 rounded bg-success/10 border border-success/25 text-success font-medium">
                  {state.captureMode === "process_loopback_exclude_self"
                    ? "Pre-vol"
                    : "Loopback"}
                </span>
              )}
            </div>
            {showMeters && isMirroring && (
              <div className="h-[2px] w-full bg-border/40">
                <div
                  className="h-full bg-success transition-[width] duration-75"
                  style={{ width: `${Math.min(100, Math.round(state.sourcePeak * 100))}%` }}
                />
              </div>
            )}
          </section>
        )}

        {/* Secondary Outputs List */}
        <div className="flex items-center justify-between px-0.5">
          <span className="text-[11px] font-semibold uppercase tracking-wider text-fg-subtle">
            Mirror outputs ({secondaryDevices.length})
          </span>
          {state.config.activeProfileId && (
            <span className="text-[10px] text-accent font-medium">
              Profile:{" "}
              {state.config.profiles.find((p) => p.id === state.config?.activeProfileId)?.name}
            </span>
          )}
        </div>

        <section className="flex-1 min-h-0 overflow-y-auto mo-scroll space-y-2 pr-0.5">
          {secondaryDevices.length === 0 ? (
            <div className="rounded-xl border border-dashed border-border-strong bg-surface/40 px-4 py-8 text-center">
              <p className="text-[13px] font-medium text-fg-muted">
                No secondary output devices found
              </p>
              <p className="text-[11px] text-fg-subtle mt-1 leading-relaxed">
                Plug in wired or USB headphones, connect a Bluetooth speaker, or attach an HDMI
                display to mirror system audio.
              </p>
            </div>
          ) : (
            secondaryDevices.map((device) => (
              <DeviceCard
                key={device.id}
                device={device}
                config={getDeviceConfig(device.id)}
                isMirroring={isMirroring}
                showMeters={showMeters}
                telemetry={state.telemetryById[device.id]}
                statusOverride={state.statusById[device.id]}
                onToggleSelected={setDeviceSelected}
                onVolumeChange={setDeviceVolume}
                onMuteToggle={setDeviceMuted}
                onBalanceChange={setDeviceBalance}
                onDelayChange={setDeviceDelay}
              />
            ))
          )}
        </section>
      </main>

      {/* Bottom Transport & Master Gain Footer */}
      <footer className="shrink-0 border-t border-border bg-surface/80 backdrop-blur px-3.5 py-3 space-y-2.5">
        <div className="flex items-center gap-2.5">
          <button
            type="button"
            aria-label={state.config.masterMuted ? "Unmute all outputs" : "Mute all outputs"}
            onClick={() => setMasterMuted(!state.config!.masterMuted)}
            className={`p-1.5 rounded-lg border transition-colors ${
              state.config.masterMuted
                ? "bg-danger/10 border-danger/30 text-danger"
                : "border-transparent text-fg-muted hover:text-fg hover:bg-surface-hover"
            }`}
            title={state.config.masterMuted ? "Unmute all mirrors" : "Mute all mirrors"}
          >
            {state.config.masterMuted || state.config.masterVolume === 0 ? (
              <VolumeX className="w-4 h-4" />
            ) : (
              <Volume2 className="w-4 h-4" />
            )}
          </button>
          <span className="text-[11px] font-medium text-fg-muted shrink-0">Mirrors</span>
          <RangeSlider
            value={state.config.masterMuted ? 0 : state.config.masterVolume}
            min={0}
            max={1}
            step={0.01}
            ariaLabel="Global mirrored output volume"
            onChange={(v) => {
              if (state.config!.masterMuted && v > 0) setMasterMuted(false);
              setMasterVolume(v);
            }}
          />
          <span className="w-9 text-right text-[11px] font-medium text-fg-muted tabular-nums">
            {state.config.masterMuted
              ? "Muted"
              : `${Math.round(state.config.masterVolume * 100)}%`}
          </span>
        </div>

        <div className="flex items-center justify-between gap-3">
          <div className="text-[11px] text-fg-subtle leading-tight">
            <span className="text-fg font-medium tabular-nums">
              {selectedSecondaryCount}
            </span>{" "}
            output{selectedSecondaryCount === 1 ? "" : "s"} selected
            {isMirroring && state.captureSampleRate > 0 && (
              <span className="ml-2 font-mono text-[10px] text-fg-subtle">
                {Math.round(state.captureSampleRate / 1000)} kHz
              </span>
            )}
          </div>

          {isMirroring ? (
            <button
              type="button"
              disabled={isBusy}
              onClick={() => void stopMirroring()}
              className="px-4 py-2 rounded-lg bg-danger/15 hover:bg-danger/25 border border-danger/35 text-danger text-[13px] font-medium inline-flex items-center gap-1.5 transition-colors disabled:opacity-50"
            >
              <Square className="w-3.5 h-3.5 fill-current" />
              Stop
            </button>
          ) : (
            <button
              type="button"
              disabled={isBusy || selectedSecondaryCount === 0}
              onClick={() => void startMirroring()}
              className="px-4 py-2 rounded-lg bg-accent hover:bg-accent-hover disabled:opacity-45 disabled:cursor-not-allowed text-white text-[13px] font-medium inline-flex items-center gap-1.5 transition-colors shadow-sm"
            >
              <Play className="w-3.5 h-3.5 fill-current" />
              {state.status === "starting" ? "Starting..." : "Start Mirroring"}
            </button>
          )}
        </div>
      </footer>

      {showProfiles && (
        <ProfilesPopover
          profiles={state.config.profiles}
          activeProfileId={state.config.activeProfileId}
          onSave={(n) => void saveProfile(n)}
          onLoad={(id) => void loadProfile(id)}
          onDelete={(id) => void deleteProfile(id)}
          onClose={() => setShowProfiles(false)}
        />
      )}

      {showSettings && (
        <SettingsModal
          config={state.config}
          appVersion={state.appVersion}
          osBuild={state.osBuild}
          captureMode={state.captureMode}
          onThemeChange={setTheme}
          onSavePreferences={savePreferences}
          onClose={() => setShowSettings(false)}
        />
      )}
    </div>
  );
}
