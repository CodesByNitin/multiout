export type DeviceType =
  | "speakers"
  | "headphones"
  | "headset"
  | "bluetooth"
  | "usb"
  | "hdmi"
  | "display_port"
  | "spdif"
  | "line_out"
  | "unknown";

export type DeviceState = "active" | "disabled" | "unplugged" | "not_present";

export type ThemeMode = "dark" | "light" | "system";

export type EngineStatus = "idle" | "starting" | "running" | "stopping" | "error";

export type CaptureMode =
  | "process_loopback_exclude_self"
  | "endpoint_loopback_fallback";

export type OutputRunState =
  | "starting"
  | "active"
  | "reconnecting"
  | "disconnected"
  | "failed"
  | "stopped";

export interface AudioDevice {
  id: string;
  name: string;
  interfaceName: string;
  deviceType: DeviceType;
  state: DeviceState;
  isDefault: boolean;
  isBluetooth: boolean;
  sampleRate: number;
  channels: number;
  bitsPerSample: number;
}

export interface DeviceConfig {
  selected: boolean;
  volume: number;
  muted: boolean;
  balance: number;
  delayMs: number;
}

export interface OutputProfile {
  id: string;
  name: string;
  devices: Record<string, DeviceConfig>;
}

export interface EngineSettings {
  baseCushionMs: number;
  preferProcessLoopback: boolean;
  fallbackMakeupGain: boolean;
  driftCorrectionEnabled: boolean;
  autoReconnect: boolean;
  showMeters: boolean;
}

export interface AppConfig {
  schemaVersion: number;
  theme: ThemeMode;
  masterVolume: number;
  masterMuted: boolean;
  startWithWindows: boolean;
  minimizeToTray: boolean;
  resumeLastSession: boolean;
  wasMirroringOnExit: boolean;
  toggleShortcut: string | null;
  muteShortcut: string | null;
  activeProfileId: string | null;
  engine: EngineSettings;
  devices: Record<string, DeviceConfig>;
  profiles: OutputProfile[];
}

export interface SessionStateEvent {
  status: EngineStatus;
  captureMode: CaptureMode | null;
  captureSampleRate: number;
  captureChannels: number;
  defaultDeviceId: string | null;
  activeOutputCount: number;
  warning: string | null;
}

export interface BootstrapState extends SessionStateEvent {
  devices: AudioDevice[];
  config: AppConfig;
  appVersion: string;
  osBuild: number;
}

export interface OutputTelemetry {
  deviceId: string;
  state: OutputRunState;
  peak: number;
  bufferFillMs: number;
  targetDelayMs: number;
  streamLatencyMs: number;
  driftPpm: number;
  underrunFrames: number;
  overrunFrames: number;
  deviceSampleRate: number;
  deviceChannels: number;
  lastError: string | null;
}

export interface TelemetryEvent {
  sourcePeak: number;
  captureSilent: boolean;
  outputs: OutputTelemetry[];
}

export interface DevicesChangedEvent {
  devices: AudioDevice[];
  defaultDeviceId: string | null;
}

export interface OutputStatusEvent {
  deviceId: string;
  state: OutputRunState;
  error: string | null;
}

export interface ErrorPayload {
  code: string;
  message: string;
}

export const DEFAULT_DEVICE_CONFIG: DeviceConfig = {
  selected: false,
  volume: 1,
  muted: false,
  balance: 0,
  delayMs: 0,
};

export const MAX_DELAY_MS = 2000;
