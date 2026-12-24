/**
 * Dual-path clipboard helper: prefers the async Clipboard API and falls back to
 * an offscreen readonly textarea + execCommand("copy") for restricted WebViews
 * or non-secure local preview origins.
 */
export async function copyTextWithFallback(text: string): Promise<boolean> {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch (err) {
      console.warn("[clipboard] navigator.clipboard.writeText failed, falling back:", err);
    }
  }

  if (typeof document === "undefined" || !document.body) {
    return false;
  }

  const prevFocused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const textarea = document.createElement("textarea");
  textarea.value = text;
  textarea.readOnly = true;
  textarea.className = "visually-hidden";
  textarea.setAttribute("aria-hidden", "true");
  textarea.tabIndex = -1;

  let copied = false;
  try {
    document.body.appendChild(textarea);
    textarea.focus({ preventScroll: true });
    textarea.select();
    textarea.setSelectionRange(0, text.length);
    copied = document.execCommand("copy");
  } catch (err) {
    console.warn("[clipboard] execCommand copy fallback failed:", err);
    copied = false;
  } finally {
    textarea.remove();
    if (prevFocused && prevFocused.isConnected) {
      try {
        prevFocused.focus({ preventScroll: true });
      } catch (err) {
        console.warn("[clipboard] restore focus failed:", err);
      }
    }
  }

  return copied;
}
