/**
 * 现代 Web 平台渐进增强与无障碍同步（遵循 modern-web-guidance）：
 * 1. <dialog closedby="any"> 在未原生支持 closedBy 的内核（如旧版 Safari）上提供基于指针坐标的轻触背景关闭兜底，并在 close 时重置 returnValue。
 * 2. :user-invalid 表单延迟校验与 ARIA aria-invalid / aria-describedby / aria-live="polite" 同步。
 */

export function attachDialogEnhancements(dialog: HTMLDialogElement | null): () => void {
  if (!dialog) {
    return () => {};
  }

  const handleClose = () => {
    dialog.returnValue = "";
  };
  dialog.addEventListener("close", handleClose);

  let cleanupFallback = () => {};
  if (!("closedBy" in HTMLDialogElement.prototype) && dialog.getAttribute("closedby") === "any") {
    let pressedOutside = false;
    const isOutside = (e: PointerEvent): boolean => {
      const r = dialog.getBoundingClientRect();
      return (
        e.clientX < r.left ||
        e.clientX > r.right ||
        e.clientY < r.top ||
        e.clientY > r.bottom
      );
    };
    const onPointerDown = (e: PointerEvent) => {
      if (e.target === dialog) {
        pressedOutside = isOutside(e);
      } else {
        pressedOutside = false;
      }
    };
    const onPointerUp = (e: PointerEvent) => {
      if (pressedOutside && e.target === dialog && isOutside(e)) {
        dialog.close();
      }
      pressedOutside = false;
    };
    dialog.addEventListener("pointerdown", onPointerDown);
    dialog.addEventListener("pointerup", onPointerUp);
    cleanupFallback = () => {
      dialog.removeEventListener("pointerdown", onPointerDown);
      dialog.removeEventListener("pointerup", onPointerUp);
    };
  }

  return () => {
    dialog.removeEventListener("close", handleClose);
    cleanupFallback();
  };
}

let liveRegionInitialized = false;

export function initFormValidationAriaSync(): void {
  if (typeof document === "undefined" || liveRegionInitialized) {
    return;
  }
  liveRegionInitialized = true;

  const announcer = document.createElement("div");
  announcer.setAttribute("aria-live", "polite");
  announcer.className = "visually-hidden";
  document.body.append(announcer);

  let announceTimer: number | undefined;
  let announcedField: Element | null = null;
  const flagged = new WeakSet<Element>();
  const announced = new WeakSet<Element>();

  const linkError = (el: HTMLElement, shown: boolean) => {
    const errorId = el.dataset.error;
    if (!errorId) return;
    const ids = (el.getAttribute("aria-describedby") || "")
      .split(/\s+/)
      .filter((id) => id && id !== errorId);
    if (shown) ids.push(errorId);
    if (ids.length > 0) {
      el.setAttribute("aria-describedby", ids.join(" "));
    } else {
      el.removeAttribute("aria-describedby");
    }
  };

  const supportsUserInvalid =
    typeof CSS !== "undefined" &&
    typeof CSS.supports === "function" &&
    CSS.supports("selector(:user-invalid)");

  const isFieldUserInvalid = (el: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement): boolean => {
    if (supportsUserInvalid) {
      return el.matches(":user-invalid");
    }
    return el.classList.contains("user-invalid-fallback");
  };

  const syncAria = (target: EventTarget | null, shouldAnnounce = false) => {
    if (!(target instanceof HTMLElement)) return;
    if (
      !(
        target instanceof HTMLInputElement ||
        target instanceof HTMLSelectElement ||
        target instanceof HTMLTextAreaElement
      )
    ) {
      return;
    }

    if (!supportsUserInvalid && shouldAnnounce) {
      const valid = target.validity.valid;
      target.classList.toggle("user-invalid-fallback", !valid);
    }

    const invalid = isFieldUserInvalid(target);
    if (invalid) {
      if (shouldAnnounce && !announced.has(target) && target.dataset.error) {
        const errNode = document.getElementById(target.dataset.error);
        if (errNode) {
          window.clearTimeout(announceTimer);
          announcer.textContent = "";
          announcedField = target;
          const text = errNode.textContent?.trim() || "";
          announceTimer = window.setTimeout(() => {
            announcer.textContent = text;
          }, 450);
          announced.add(target);
        }
      }
      target.setAttribute("aria-invalid", "true");
      linkError(target, true);
      flagged.add(target);
    } else if (flagged.has(target) || target.getAttribute("aria-invalid") !== "true") {
      target.setAttribute("aria-invalid", "false");
      linkError(target, false);
      flagged.delete(target);
      announced.delete(target);
      if (announcedField === target) {
        window.clearTimeout(announceTimer);
        announcer.textContent = "";
      }
    }
  };

  document.querySelectorAll("input, select, textarea").forEach((el) => syncAria(el, false));
  document.addEventListener("blur", (e) => syncAria(e.target, true), true);
  document.addEventListener("input", (e) => syncAria(e.target, false));
  document.addEventListener("change", (e) => syncAria(e.target, true), true);
  document.addEventListener(
    "invalid",
    (e) => {
      if (e.target instanceof Element) {
        announced.add(e.target);
      }
      syncAria(e.target, false);
    },
    true,
  );
}
