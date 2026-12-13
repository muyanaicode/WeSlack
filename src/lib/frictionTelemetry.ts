export type UxSignalKey =
  | "cmdKOpens"
  | "keyboardNavSteps"
  | "primaryHandoffs"
  | "overflowMenuActions"
  | "dismissedCards"
  | "undoSaves"
  | "sidecarModeSwitches";

export interface UxTelemetryCounters {
  cmdKOpens: number;
  keyboardNavSteps: number;
  primaryHandoffs: number;
  overflowMenuActions: number;
  dismissedCards: number;
  undoSaves: number;
  sidecarModeSwitches: number;
  updatedAt: string;
}

const STORAGE_KEY = "weslack_ux_telemetry_v1";

function emptyCounters(): UxTelemetryCounters {
  return {
    cmdKOpens: 0,
    keyboardNavSteps: 0,
    primaryHandoffs: 0,
    overflowMenuActions: 0,
    dismissedCards: 0,
    undoSaves: 0,
    sidecarModeSwitches: 0,
    updatedAt: "",
  };
}

export function readUxTelemetry(): UxTelemetryCounters {
  if (typeof window === "undefined") return emptyCounters();
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return emptyCounters();
    const parsed = JSON.parse(raw) as Partial<UxTelemetryCounters>;
    return { ...emptyCounters(), ...parsed };
  } catch (err) {
    console.warn("[WeSlack] telemetry read fallback:", err);
    return emptyCounters();
  }
}

export function recordUxSignal(key: UxSignalKey): UxTelemetryCounters {
  const cur = readUxTelemetry();
  const next: UxTelemetryCounters = {
    ...cur,
    [key]: (cur[key] ?? 0) + 1,
    updatedAt: new Date().toISOString().slice(0, 16).replace("T", " "),
  };
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
    } catch (err) {
      console.warn("[WeSlack] telemetry write skipped:", err);
    }
  }
  return next;
}

export function resetUxTelemetry(): UxTelemetryCounters {
  const fresh = emptyCounters();
  if (typeof window !== "undefined") {
    try {
      window.localStorage.removeItem(STORAGE_KEY);
    } catch (err) {
      console.warn("[WeSlack] telemetry reset skipped:", err);
    }
  }
  return fresh;
}
