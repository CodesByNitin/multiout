import { useState } from "react";
import {
  AlertTriangle,
  Check,
  SlidersHorizontal,
  Volume2,
  VolumeX,
} from "lucide-react";
import { DeviceIcon, RangeSlider } from "../../components/primitives";
import type {
  AudioDevice,
  DeviceConfig,
  OutputRunState,
  OutputTelemetry,
} from "../../types/audio";
import { MAX_DELAY_MS } from "../../types/audio";

interface DeviceCardProps {
  device: AudioDevice;
  config: DeviceConfig;
  isMirroring: boolean;
  showMeters: boolean;
  telemetry?: OutputTelemetry | undefined;
  statusOverride?: { state: OutputRunState; error: string | null } | undefined;
  onToggleSelected: (deviceId: string, selected: boolean) => void;
  onVolumeChange: (deviceId: string, volume: number) => void;
  onMuteToggle: (deviceId: string, muted: boolean) => void;
  onBalanceChange: (deviceId: string, balance: number) => void;
  onDelayChange: (deviceId: string, delayMs: number) => void;
}

function formatFormat(sampleRate: number, channels: number): string {
  if (!sampleRate) return "";
  const khz = sampleRate % 1000 === 0 ? `${sampleRate / 1000}` : (sampleRate / 1000).toFixed(1);
  const ch = channels === 1 ? "Mono" : channels === 2 ? "Stereo" : `${channels}ch`;
  return `${khz} kHz · ${ch}`;
}

function statusMeta(
  device: AudioDevice,
  isSelected: boolean,
  isMirroring: boolean,
  runState?: OutputRunState,
): { label: string; dotClass: string; textClass: string } {
  if (device.state === "unplugged") {
    return {
      label: "Unplugged",
      dotClass: "bg-fg-subtle",
      textClass: "text-fg-subtle",
    };
  }
  if (device.state === "disabled") {
    return {
      label: "Disabled",
      dotClass: "bg-fg-subtle",
      textClass: "text-fg-subtle",
    };
  }
  if (isMirroring && isSelected) {
    switch (runState) {
      case "active":
        return {
          label: "Mirroring",
          dotClass: "bg-success",
          textClass: "text-success",
        };
      case "reconnecting":
        return {
          label: "Reconnecting",
          dotClass: "bg-warning animate-pulse",
          textClass: "text-warning",
        };
      case "failed":
      case "disconnected":
        return {
          label: "Unavailable",
          dotClass: "bg-danger",
          textClass: "text-danger",
        };
      case "starting":
        return {
          label: "Starting",
          dotClass: "bg-accent animate-pulse",
          textClass: "text-accent",
        };
      default:
        break;
    }
  }
  return {
    label: "Ready",
    dotClass: "bg-success/80",
    textClass: "text-fg-subtle",
  };
}

function formatBalance(balance: number): string {
  if (Math.abs(balance) < 0.02) return "C";
  const pct = Math.round(Math.abs(balance) * 100);
  return balance < 0 ? `L ${pct}%` : `R ${pct}%`;
}

export function DeviceCard({
  device,
  config,
  isMirroring,
  showMeters,
  telemetry,
  statusOverride,
  onToggleSelected,
  onVolumeChange,
  onMuteToggle,
  onBalanceChange,
  onDelayChange,
}: DeviceCardProps) {
  const [expanded, setExpanded] = useState(false);

  const available = device.state === "active";
  const runState = statusOverride?.state ?? telemetry?.state;
  const lastError = statusOverride?.error ?? telemetry?.lastError ?? null;
  const status = statusMeta(device, config.selected, isMirroring, runState);
  const volPct = Math.round(config.volume * 100);
  const meterWidth =
    isMirroring && config.selected && !config.muted && showMeters
      ? Math.min(100, Math.round((telemetry?.peak ?? 0) * 100))
      : 0;

  return (
    <div
      className={`relative rounded-xl border transition-colors overflow-hidden ${
        config.selected
          ? "bg-surface border-accent/45 shadow-[0_1px_0_0_rgb(var(--accent)/0.08)]"
          : "bg-surface/80 border-border hover:border-border-strong"
      } ${!available ? "opacity-65" : ""}`}
    >
      <div className="p-3">
        {/* Top row: checkbox, icon, device name + status, tune button */}
        <div className="flex items-start gap-2.5">
          <button
            type="button"
            role="checkbox"
            aria-checked={config.selected}
            aria-label={`Select ${device.name}`}
            onClick={() => onToggleSelected(device.id, !config.selected)}
            className={`mt-0.5 w-4.5 h-4.5 shrink-0 rounded-[5px] border flex items-center justify-center transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50 ${
              config.selected
                ? "bg-accent border-accent text-white"
                : "bg-bg border-border-strong hover:border-fg-subtle"
            }`}
            style={{ width: 18, height: 18 }}
          >
            {config.selected && <Check className="w-3 h-3 stroke-[3]" />}
          </button>

          <div
            className={`w-8 h-8 shrink-0 rounded-lg flex items-center justify-center border ${
              config.selected
                ? "bg-accent-soft/60 border-accent/30 text-accent"
                : "bg-bg border-border text-fg-muted"
            }`}
          >
            <DeviceIcon
              type={device.deviceType}
              isBluetooth={device.isBluetooth}
              className="w-4 h-4"
            />
          </div>

          <div className="flex-1 min-w-0">
            <div className="flex items-center gap-1.5 min-w-0">
              <span className="text-[13px] font-medium text-fg truncate" title={device.name}>
                {device.name}
              </span>
              {device.isBluetooth && (
                <span className="shrink-0 text-[10px] font-medium px-1.5 py-0.5 rounded bg-accent-soft/70 text-accent">
                  BT
                </span>
              )}
            </div>
            <div className="flex items-center gap-2 mt-0.5 text-[11px]">
              <span className={`inline-flex items-center gap-1 font-medium ${status.textClass}`}>
                <span className={`w-1.5 h-1.5 rounded-full ${status.dotClass}`} />
                {status.label}
              </span>
              {device.sampleRate > 0 && (
                <span className="text-fg-subtle tabular-nums">
                  {formatFormat(device.sampleRate, device.channels)}
                </span>
              )}
              {config.delayMs > 0 && (
                <span className="text-fg-muted tabular-nums">+{config.delayMs} ms</span>
              )}
            </div>
          </div>

          <button
            type="button"
            aria-label={`Tune ${device.name}`}
            aria-expanded={expanded}
            onClick={() => setExpanded((prev) => !prev)}
            className={`p-1.5 rounded-md border transition-colors ${
              expanded
                ? "bg-accent-soft/50 border-accent/30 text-accent"
                : "border-transparent text-fg-subtle hover:text-fg hover:bg-surface-hover"
            }`}
            title="Delay, balance & diagnostics"
          >
            <SlidersHorizontal className="w-3.5 h-3.5" />
          </button>
        </div>

        {/* Inline volume row */}
        <div className="flex items-center gap-2.5 mt-2.5 pl-[28px]">
          <button
            type="button"
            aria-label={config.muted ? `Unmute ${device.name}` : `Mute ${device.name}`}
            onClick={() => onMuteToggle(device.id, !config.muted)}
            className={`p-1 rounded-md transition-colors ${
              config.muted
                ? "text-danger bg-danger/10 hover:bg-danger/15"
                : "text-fg-muted hover:text-fg hover:bg-surface-hover"
            }`}
            title={config.muted ? "Unmute" : "Mute"}
          >
            {config.muted || config.volume === 0 ? (
              <VolumeX className="w-3.5 h-3.5" />
            ) : (
              <Volume2 className="w-3.5 h-3.5" />
            )}
          </button>

          <RangeSlider
            value={config.muted ? 0 : config.volume}
            min={0}
            max={1}
            step={0.01}
            ariaLabel={`Volume for ${device.name}`}
            onChange={(v) => {
              if (config.muted && v > 0) {
                onMuteToggle(device.id, false);
              }
              onVolumeChange(device.id, v);
            }}
          />

          <span className="w-9 text-right text-[11px] font-medium text-fg-muted tabular-nums">
            {config.muted ? "Muted" : `${volPct}%`}
          </span>
        </div>

        {/* Inline per-device error (never blocks other devices) */}
        {isMirroring && config.selected && lastError && (
          <div className="mt-2 ml-[28px] flex items-start gap-1.5 rounded-lg bg-warning/10 border border-warning/25 px-2.5 py-1.5 text-[11px] text-warning leading-snug">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
            <span className="break-words">{lastError}</span>
          </div>
        )}

        {/* Expandable balance, delay compensation & live diagnostics */}
        {expanded && (
          <div className="mt-3 pt-2.5 ml-[28px] border-t border-border space-y-3">
            {/* Balance */}
            <div>
              <div className="flex items-center justify-between text-[11px] mb-1">
                <span className="text-fg-muted font-medium">Balance</span>
                <button
                  type="button"
                  onClick={() => onBalanceChange(device.id, 0)}
                  className="text-fg-subtle hover:text-fg tabular-nums"
                  title="Reset balance to center"
                >
                  {formatBalance(config.balance)}
                </button>
              </div>
              <RangeSlider
                value={config.balance}
                min={-1}
                max={1}
                step={0.02}
                ariaLabel={`Balance for ${device.name}`}
                onChange={(v) => onBalanceChange(device.id, v)}
                onDoubleClick={() => onBalanceChange(device.id, 0)}
              />
            </div>

            {/* Delay compensation */}
            <div>
              <div className="flex items-center justify-between text-[11px] mb-1">
                <span className="text-fg-muted font-medium">Delay compensation</span>
                <div className="flex items-center gap-1.5">
                  <input
                    type="number"
                    min={0}
                    max={MAX_DELAY_MS}
                    step={5}
                    value={config.delayMs}
                    aria-label={`Delay milliseconds for ${device.name}`}
                    onChange={(e) => {
                      const num = Math.max(0, Math.min(MAX_DELAY_MS, Number(e.target.value) || 0));
                      onDelayChange(device.id, Math.round(num));
                    }}
                    className="w-16 rounded border border-border-strong bg-bg px-1.5 py-0.5 text-right text-[11px] text-fg tabular-nums focus:outline-none focus:border-accent"
                  />
                  <span className="text-fg-subtle">ms</span>
                </div>
              </div>
              <RangeSlider
                value={config.delayMs}
                min={0}
                max={500}
                step={5}
                ariaLabel={`Delay slider for ${device.name}`}
                onChange={(v) => onDelayChange(device.id, Math.round(v))}
              />
              <div className="flex items-center justify-between mt-1.5 gap-1">
                <span className="text-[10px] text-fg-subtle leading-tight">
                  {device.isBluetooth
                    ? "Bluetooth codec delay is hidden from Windows; delay faster outputs to align."
                    : "Add delay to align faster wired/USB outputs with Bluetooth."}
                </span>
                <div className="flex items-center gap-1 shrink-0">
                  {[0, 120, 180].map((preset) => (
                    <button
                      key={preset}
                      type="button"
                      onClick={() => onDelayChange(device.id, preset)}
                      className={`px-1.5 py-0.5 rounded text-[10px] tabular-nums border transition-colors ${
                        config.delayMs === preset
                          ? "bg-accent-soft border-accent/40 text-accent"
                          : "border-border text-fg-subtle hover:text-fg hover:border-border-strong"
                      }`}
                    >
                      {preset}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            {/* Live telemetry readout */}
            {isMirroring && config.selected && telemetry && (
              <div className="grid grid-cols-2 gap-x-3 gap-y-1 rounded-lg bg-bg border border-border px-2.5 py-2 text-[10px] font-mono">
                <div className="flex justify-between">
                  <span className="text-fg-subtle">WASAPI lat</span>
                  <span className="text-fg tabular-nums">
                    {telemetry.streamLatencyMs.toFixed(1)} ms
                  </span>
                </div>
                <div className="flex justify-between">
                  <span className="text-fg-subtle">Buffer fill</span>
                  <span className="text-fg tabular-nums">
                    {telemetry.bufferFillMs.toFixed(1)} ms
                  </span>
                </div>
                <div className="flex justify-between">
                  <span className="text-fg-subtle">Drift trim</span>
                  <span className="text-fg tabular-nums">
                    {telemetry.driftPpm >= 0 ? "+" : ""}
                    {telemetry.driftPpm.toFixed(0)} ppm
                  </span>
                </div>
                <div className="flex justify-between">
                  <span className="text-fg-subtle">Drop/Under</span>
                  <span className="text-fg tabular-nums">
                    {telemetry.overrunFrames}/{telemetry.underrunFrames}
                  </span>
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      {/* Subtle live level meter strip along bottom edge */}
      {showMeters && isMirroring && config.selected && (
        <div className="h-[2px] w-full bg-border/40">
          <div
            className="h-full bg-accent transition-[width] duration-75"
            style={{ width: `${meterWidth}%` }}
          />
        </div>
      )}
    </div>
  );
}
