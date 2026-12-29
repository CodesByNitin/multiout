import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { audioService } from "../services/audioService";
import type {
  AppConfig,
  AudioDevice,
  CaptureMode,
  DeviceConfig,
  DevicesChangedEvent,
  EngineSettings,
  EngineStatus,
  ErrorPayload,
  OutputRunState,
  OutputStatusEvent,
  OutputTelemetry,
  SessionStateEvent,
  TelemetryEvent,
  ThemeMode,
} from "../types/audio";
import { DEFAULT_DEVICE_CONFIG } from "../types/audio";

export interface MultiOutState {
  ready: boolean;
  devices: AudioDevice[];
  defaultDeviceId: string | null;
  config: AppConfig | null;
  status: EngineStatus;
  captureMode: CaptureMode | null;
  captureSampleRate: number;
  captureChannels: number;
  activeOutputCount: number;
  warning: string | null;
  error: string | null;
  appVersion: string;
  osBuild: number;
  sourcePeak: number;
  captureSilent: boolean;
  telemetryById: Record<string, OutputTelemetry>;
  statusById: Record<string, { state: OutputRunState; error: string | null }>;
}

function applyThemeClass(theme: ThemeMode) {
  const root = document.documentElement;
  const prefersDark =
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches;
  const useDark = theme === "dark" || (theme === "system" && prefersDark);
  root.classList.toggle("dark", useDark);
}

function extractMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object" && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return "An unexpected error occurred.";
}

export function useMultiOut() {
  const [state, setState] = useState<MultiOutState>({
    ready: false,
    devices: [],
    defaultDeviceId: null,
    config: null,
    status: "idle",
    captureMode: null,
    captureSampleRate: 0,
    captureChannels: 0,
    activeOutputCount: 0,
    warning: null,
    error: null,
    appVersion: "1.0.0",
    osBuild: 0,
    sourcePeak: 0,
    captureSilent: true,
    telemetryById: {},
    statusById: {},
  });

  const statusRef = useRef<EngineStatus>("idle");
  statusRef.current = state.status;

  const bootstrap = useCallback(async () => {
    try {
      const data = await audioService.getBootstrapState();
      applyThemeClass(data.config.theme);
      setState((prev) => ({
        ...prev,
        ready: true,
        devices: data.devices,
        defaultDeviceId: data.defaultDeviceId,
        config: data.config,
        status: data.status,
        captureMode: data.captureMode,
        captureSampleRate: data.captureSampleRate,
        captureChannels: data.captureChannels,
        activeOutputCount: data.activeOutputCount,
        warning: data.warning,
        appVersion: data.appVersion,
        osBuild: data.osBuild,
      }));
    } catch (err) {
      setState((prev) => ({
        ...prev,
        ready: true,
        error: extractMessage(err),
      }));
    }
  }, []);

  useEffect(() => {
    void bootstrap();

    const unlistenPromises = [
      listen<DevicesChangedEvent>("multiout://devices-changed", (ev) => {
        setState((prev) => ({
          ...prev,
          devices: ev.payload.devices,
          defaultDeviceId: ev.payload.defaultDeviceId,
        }));
      }),
      listen<SessionStateEvent>("multiout://session-state", (ev) => {
        setState((prev) => ({
          ...prev,
          status: ev.payload.status,
          captureMode: ev.payload.captureMode,
          captureSampleRate: ev.payload.captureSampleRate,
          captureChannels: ev.payload.captureChannels,
          defaultDeviceId: ev.payload.defaultDeviceId,
          activeOutputCount: ev.payload.activeOutputCount,
          warning: ev.payload.warning,
          ...(ev.payload.status !== "running"
            ? { sourcePeak: 0, telemetryById: {}, statusById: {} }
            : {}),
        }));
      }),
      listen<TelemetryEvent>("multiout://telemetry", (ev) => {
        const nextMap: Record<string, OutputTelemetry> = {};
        for (const out of ev.payload.outputs) {
          nextMap[out.deviceId] = out;
        }
        setState((prev) => ({
          ...prev,
          sourcePeak: ev.payload.sourcePeak,
          captureSilent: ev.payload.captureSilent,
          telemetryById: nextMap,
        }));
      }),
      listen<OutputStatusEvent>("multiout://output-status", (ev) => {
        setState((prev) => ({
          ...prev,
          statusById: {
            ...prev.statusById,
            [ev.payload.deviceId]: {
              state: ev.payload.state,
              error: ev.payload.error,
            },
          },
        }));
      }),
      listen<ErrorPayload>("multiout://error", (ev) => {
        setState((prev) => ({ ...prev, error: ev.payload.message }));
      }),
      listen<string>("multiout://shortcut-action", (ev) => {
        if (ev.payload === "toggle_mirroring") {
          if (statusRef.current === "running") {
            void audioService.stopMirroring().catch(() => {});
          } else {
            void audioService.startMirroring().catch((err) => {
              setState((prev) => ({ ...prev, error: extractMessage(err) }));
            });
          }
        } else if (ev.payload === "toggle_mute") {
          void audioService.getBootstrapState().then((data) => {
            setState((prev) => ({ ...prev, config: data.config }));
          });
        }
      }),
    ];

    return () => {
      for (const p of unlistenPromises) {
        void p.then((fn) => fn());
      }
    };
  }, [bootstrap]);

  const getDeviceConfig = useCallback(
    (deviceId: string): DeviceConfig => {
      return state.config?.devices[deviceId] ?? DEFAULT_DEVICE_CONFIG;
    },
    [state.config],
  );

  const patchLocalDeviceConfig = useCallback(
    (deviceId: string, patch: Partial<DeviceConfig>) => {
      setState((prev) => {
        if (!prev.config) return prev;
        const current = prev.config.devices[deviceId] ?? DEFAULT_DEVICE_CONFIG;
        return {
          ...prev,
          config: {
            ...prev.config,
            devices: {
              ...prev.config.devices,
              [deviceId]: { ...current, ...patch },
            },
          },
        };
      });
    },
    [],
  );

  const refreshDevices = useCallback(async () => {
    try {
      const devices = await audioService.refreshDevices();
      const def = devices.find((d) => d.isDefault)?.id ?? null;
      setState((prev) => ({ ...prev, devices, defaultDeviceId: def, error: null }));
    } catch (err) {
      setState((prev) => ({ ...prev, error: extractMessage(err) }));
    }
  }, []);

  const startMirroring = useCallback(async () => {
    setState((prev) => ({ ...prev, error: null, status: "starting" }));
    try {
      const ev = await audioService.startMirroring();
      setState((prev) => ({
        ...prev,
        status: ev.status,
        captureMode: ev.captureMode,
        captureSampleRate: ev.captureSampleRate,
        captureChannels: ev.captureChannels,
        defaultDeviceId: ev.defaultDeviceId,
        activeOutputCount: ev.activeOutputCount,
        warning: ev.warning,
      }));
    } catch (err) {
      setState((prev) => ({
        ...prev,
        status: "idle",
        error: extractMessage(err),
      }));
    }
  }, []);

  const stopMirroring = useCallback(async () => {
    try {
      const ev = await audioService.stopMirroring();
      setState((prev) => ({
        ...prev,
        status: ev.status,
        captureMode: null,
        activeOutputCount: 0,
        warning: null,
        sourcePeak: 0,
        telemetryById: {},
        statusById: {},
      }));
    } catch (err) {
      setState((prev) => ({ ...prev, error: extractMessage(err) }));
    }
  }, []);

  const setDeviceSelected = useCallback(
    async (deviceId: string, selected: boolean) => {
      patchLocalDeviceConfig(deviceId, { selected });
      setState((prev) =>
        prev.config
          ? { ...prev, config: { ...prev.config, activeProfileId: null } }
          : prev,
      );
      try {
        await audioService.setDeviceSelected(deviceId, selected);
      } catch (err) {
        setState((prev) => ({ ...prev, error: extractMessage(err) }));
      }
    },
    [patchLocalDeviceConfig],
  );

  const setDeviceVolume = useCallback(
    (deviceId: string, volume: number) => {
      patchLocalDeviceConfig(deviceId, { volume });
      void audioService.setDeviceVolume(deviceId, volume).catch(() => {});
    },
    [patchLocalDeviceConfig],
  );

  const setDeviceMuted = useCallback(
    (deviceId: string, muted: boolean) => {
      patchLocalDeviceConfig(deviceId, { muted });
      void audioService.setDeviceMuted(deviceId, muted).catch(() => {});
    },
    [patchLocalDeviceConfig],
  );

  const setDeviceBalance = useCallback(
    (deviceId: string, balance: number) => {
      patchLocalDeviceConfig(deviceId, { balance });
      void audioService.setDeviceBalance(deviceId, balance).catch(() => {});
    },
    [patchLocalDeviceConfig],
  );

  const setDeviceDelay = useCallback(
    (deviceId: string, delayMs: number) => {
      patchLocalDeviceConfig(deviceId, { delayMs });
      void audioService.setDeviceDelay(deviceId, delayMs).catch(() => {});
    },
    [patchLocalDeviceConfig],
  );

  const setMasterVolume = useCallback((masterVolume: number) => {
    setState((prev) =>
      prev.config ? { ...prev, config: { ...prev.config, masterVolume } } : prev,
    );
    void audioService.setMasterVolume(masterVolume).catch(() => {});
  }, []);

  const setMasterMuted = useCallback((masterMuted: boolean) => {
    setState((prev) =>
      prev.config ? { ...prev, config: { ...prev.config, masterMuted } } : prev,
    );
    void audioService.setMasterMuted(masterMuted).catch(() => {});
  }, []);

  const setTheme = useCallback((theme: ThemeMode) => {
    applyThemeClass(theme);
    setState((prev) =>
      prev.config ? { ...prev, config: { ...prev.config, theme } } : prev,
    );
    void audioService.setTheme(theme).catch(() => {});
  }, []);

  const savePreferences = useCallback(
    async (params: {
      startWithWindows: boolean;
      minimizeToTray: boolean;
      resumeLastSession: boolean;
      toggleShortcut: string | null;
      muteShortcut: string | null;
      engine: EngineSettings;
    }) => {
      try {
        const updated = await audioService.updatePreferences(params);
        setState((prev) => ({ ...prev, config: updated, error: null }));
      } catch (err) {
        setState((prev) => ({ ...prev, error: extractMessage(err) }));
        throw err;
      }
    },
    [],
  );

  const saveProfile = useCallback(async (name: string) => {
    try {
      const profiles = await audioService.saveProfile(name);
      const newest = profiles.find(
        (p) => p.name.toLowerCase() === name.trim().toLowerCase(),
      );
      setState((prev) =>
        prev.config
          ? {
              ...prev,
              config: {
                ...prev.config,
                profiles,
                activeProfileId: newest?.id ?? prev.config.activeProfileId,
              },
              error: null,
            }
          : prev,
      );
    } catch (err) {
      setState((prev) => ({ ...prev, error: extractMessage(err) }));
    }
  }, []);

  const loadProfile = useCallback(async (profileId: string) => {
    try {
      const updated = await audioService.loadProfile(profileId);
      setState((prev) => ({ ...prev, config: updated, error: null }));
    } catch (err) {
      setState((prev) => ({ ...prev, error: extractMessage(err) }));
    }
  }, []);

  const deleteProfile = useCallback(async (profileId: string) => {
    try {
      const profiles = await audioService.deleteProfile(profileId);
      setState((prev) =>
        prev.config
          ? {
              ...prev,
              config: {
                ...prev.config,
                profiles,
                activeProfileId:
                  prev.config.activeProfileId === profileId
                    ? null
                    : prev.config.activeProfileId,
              },
            }
          : prev,
      );
    } catch (err) {
      setState((prev) => ({ ...prev, error: extractMessage(err) }));
    }
  }, []);

  const clearError = useCallback(() => {
    setState((prev) => ({ ...prev, error: null }));
  }, []);

  return {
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
  };
}
