/**
 * Per-chat persistent composer drafts and double-send lock.
 * Keeps unsent text isolated per conversation and skips family-locked sessions
 * when persisting to localStorage.
 */
export const DRAFTS_STORAGE_KEY = "weslack_drafts_v1";
export const MAX_PERSISTED_DRAFTS = 20;

export interface SwitchDraftResult {
  nextDrafts: Record<string, string>;
  nextText: string;
}

export interface AfterSendResult {
  clearInput: boolean;
  nextDrafts: Record<string, string>;
}

export interface SendLock {
  tryAcquire: (key: string) => boolean;
  release: (key: string) => void;
}

function isFamilyLockedKey(key: string, familySessionIds?: ReadonlySet<string>): boolean {
  if (!key) return true;
  if (key.includes("family_inner")) return true;
  if (familySessionIds && familySessionIds.has(key)) return true;
  return false;
}

function getDefaultStorage(): Storage | null {
  if (typeof window === "undefined") return null;
  try {
    return window.localStorage;
  } catch (err) {
    console.warn("[composerDrafts] localStorage unavailable:", err);
    return null;
  }
}

export function switchChatDraft(
  drafts: Record<string, string>,
  fromId: string,
  currentText: string,
  toId: string,
): SwitchDraftResult {
  const nextDrafts: Record<string, string> = { ...drafts };

  if (fromId === toId) {
    return { nextDrafts, nextText: currentText };
  }

  if (fromId) {
    if (currentText.trim().length > 0) {
      nextDrafts[fromId] = currentText;
    } else {
      delete nextDrafts[fromId];
    }
  }

  const nextText = toId ? (nextDrafts[toId] ?? "") : "";
  if (toId) {
    delete nextDrafts[toId];
  }

  return { nextDrafts, nextText };
}

export function afterSendDraft(
  openChatId: string,
  sentToChatId: string,
  currentText: string,
  sentText: string,
  drafts: Record<string, string>,
): AfterSendResult {
  const nextDrafts: Record<string, string> = { ...drafts };

  if (openChatId === sentToChatId) {
    delete nextDrafts[sentToChatId];
    return {
      clearInput: currentText === sentText,
      nextDrafts,
    };
  }

  if (nextDrafts[sentToChatId] === sentText) {
    delete nextDrafts[sentToChatId];
  }

  return {
    clearInput: false,
    nextDrafts,
  };
}

export function createSendLock(): SendLock {
  const active = new Set<string>();
  return {
    tryAcquire(key: string): boolean {
      if (active.has(key)) return false;
      active.add(key);
      return true;
    },
    release(key: string): void {
      active.delete(key);
    },
  };
}

export function loadPersistedDrafts(storage?: Storage | null): Record<string, string> {
  const store = storage === undefined ? getDefaultStorage() : storage;
  if (!store) return {};

  try {
    const raw = store.getItem(DRAFTS_STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return {};
    }
    const result: Record<string, string> = {};
    const entries = Object.entries(parsed as Record<string, unknown>)
      .filter(
        (entry): entry is [string, string] =>
          !isFamilyLockedKey(entry[0]) &&
          typeof entry[1] === "string" &&
          entry[1].trim().length > 0,
      )
      .slice(-MAX_PERSISTED_DRAFTS);

    for (const [chatId, text] of entries) {
      result[chatId] = text;
    }
    return result;
  } catch (err) {
    console.warn("[composerDrafts] failed to load persisted drafts:", err);
    return {};
  }
}

export function savePersistedDrafts(
  drafts: Record<string, string>,
  familySessionIds?: ReadonlySet<string>,
  storage?: Storage | null,
): void {
  const store = storage === undefined ? getDefaultStorage() : storage;
  if (!store) return;

  try {
    const entries = Object.entries(drafts)
      .filter(
        ([chatId, text]) =>
          !isFamilyLockedKey(chatId, familySessionIds) &&
          typeof text === "string" &&
          text.trim().length > 0,
      )
      .slice(-MAX_PERSISTED_DRAFTS);

    if (entries.length === 0) {
      store.removeItem(DRAFTS_STORAGE_KEY);
      return;
    }

    const payload: Record<string, string> = {};
    for (const [chatId, text] of entries) {
      payload[chatId] = text;
    }
    store.setItem(DRAFTS_STORAGE_KEY, JSON.stringify(payload));
  } catch (err) {
    console.warn("[composerDrafts] failed to save persisted drafts:", err);
  }
}
