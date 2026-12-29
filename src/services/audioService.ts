import { invoke } from "@tauri-apps/api/core";
import type {
  AppConfig,
  AudioDevice,
  BootstrapState,
  EngineSettings,
  OutputProfile,
  SessionStateEvent,
  ThemeMode,
} from "../types/audio";

/** Strictly typed IPC boundary between the React UI and Rust backend. */
export const audioService = {
  getBootstrapState(): Promise<BootstrapState> {
    return invoke<BootstrapState>("get_bootstrap_state");
  },

  refreshDevices(): Promise<AudioDevice[]> {
    return invoke<AudioDevice[]>("refresh_devices");
  },

  startMirroring(): Promise<SessionStateEvent> {
    return invoke<SessionStateEvent>("start_mirroring");
  },

  stopMirroring(): Promise<SessionStateEvent> {
    return invoke<SessionStateEvent>("stop_mirroring");
  },

  setDeviceSelected(deviceId: string, selected: boolean): Promise<void> {
    return invoke("set_device_selected", { deviceId, selected });
  },

  setDeviceVolume(deviceId: string, volume: number): Promise<void> {
    return invoke("set_device_volume", { deviceId, volume });
  },

  setDeviceMuted(deviceId: string, muted: boolean): Promise<void> {
    return invoke("set_device_muted", { deviceId, muted });
  },

  setDeviceBalance(deviceId: string, balance: number): Promise<void> {
    return invoke("set_device_balance", { deviceId, balance });
  },

  setDeviceDelay(deviceId: string, delayMs: number): Promise<void> {
    return invoke("set_device_delay", { deviceId, delayMs });
  },

  setMasterVolume(volume: number): Promise<void> {
    return invoke("set_master_volume", { volume });
  },

  setMasterMuted(muted: boolean): Promise<void> {
    return invoke("set_master_muted", { muted });
  },

  setTheme(theme: ThemeMode): Promise<void> {
    return invoke("set_theme", { theme });
  },

  updatePreferences(params: {
    startWithWindows: boolean;
    minimizeToTray: boolean;
    resumeLastSession: boolean;
    toggleShortcut: string | null;
    muteShortcut: string | null;
    engine: EngineSettings;
  }): Promise<AppConfig> {
    return invoke<AppConfig>("update_preferences", params);
  },

  saveProfile(name: string): Promise<OutputProfile[]> {
    return invoke<OutputProfile[]>("save_profile", { name });
  },

  loadProfile(profileId: string): Promise<AppConfig> {
    return invoke<AppConfig>("load_profile", { profileId });
  },

  deleteProfile(profileId: string): Promise<OutputProfile[]> {
    return invoke<OutputProfile[]>("delete_profile", { profileId });
  },
};
