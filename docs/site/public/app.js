/* WeSlack Flagship Landing Interactions — zero external deps */
(function initThemeToggle() {
  const STORAGE_KEY = "weslack-color-scheme";
  const toggleBtn = document.getElementById("page-theme-toggle");
  const metaScheme = document.querySelector('meta[name="color-scheme"]');
  if (!toggleBtn || !metaScheme) return;

  const getSystemDark = () => window.matchMedia("(prefers-color-scheme: dark)").matches;

  const applyScheme = (scheme) => {
    if (scheme === "light" || scheme === "dark") {
      metaScheme.setAttribute("content", scheme);
      document.documentElement.dataset.theme = scheme;
    } else {
      metaScheme.setAttribute("content", "light dark");
      delete document.documentElement.dataset.theme;
    }
  };

  toggleBtn.addEventListener("click", () => {
    let stored = null;
    try {
      stored = window.localStorage.getItem(STORAGE_KEY);
    } catch (err) {
      console.warn("[WeSlack] theme read skipped:", err);
    }
    const currentIsDark = stored ? stored === "dark" : getSystemDark();
    const target = currentIsDark ? "light" : "dark";
    const matchesSystem = target === (getSystemDark() ? "dark" : "light");
    try {
      if (matchesSystem) {
        window.localStorage.removeItem(STORAGE_KEY);
      } else {
        window.localStorage.setItem(STORAGE_KEY, target);
      }
    } catch (err) {
      console.warn("[WeSlack] theme persist skipped:", err);
    }
    applyScheme(matchesSystem ? null : target);
  });

  window.addEventListener("storage", (ev) => {
    if (ev.key !== STORAGE_KEY) return;
    applyScheme(ev.newValue === "light" || ev.newValue === "dark" ? ev.newValue : null);
  });
})();

(function initTheater() {
  const theater = document.getElementById("live-theater");
  const tabs = [...document.querySelectorAll(".theater-tab")];
  const panels = [...document.querySelectorAll(".theater-panel")];
  const themeChips = [...document.querySelectorAll(".theme-chip")];

  const activateTab = (targetTab, shouldFocus = false) => {
    const key = targetTab.getAttribute("data-scenario");
    for (const tab of tabs) {
      const active = tab === targetTab;
      tab.setAttribute("aria-selected", active ? "true" : "false");
      tab.tabIndex = active ? 0 : -1;
    }
    for (const panel of panels) {
      panel.hidden = panel.id !== "panel-" + key;
    }
    if (shouldFocus) targetTab.focus();
  };

  for (const tab of tabs) {
    tab.addEventListener("click", () => activateTab(tab, false));
    tab.addEventListener("keydown", (ev) => {
      const idx = tabs.indexOf(tab);
      if (idx < 0) return;
      if (ev.key === "ArrowRight") {
        ev.preventDefault();
        activateTab(tabs[(idx + 1) % tabs.length], true);
      } else if (ev.key === "ArrowLeft") {
        ev.preventDefault();
        activateTab(tabs[(idx - 1 + tabs.length) % tabs.length], true);
      } else if (ev.key === "Home") {
        ev.preventDefault();
        activateTab(tabs[0], true);
      } else if (ev.key === "End") {
        ev.preventDefault();
        activateTab(tabs[tabs.length - 1], true);
      }
    });
  }

  for (const chip of themeChips) {
    chip.addEventListener("click", () => {
      const mode = chip.getAttribute("data-theater-mode");
      if (!theater || (mode !== "light" && mode !== "dark")) return;
      theater.setAttribute("data-theater-theme", mode);
      for (const c of themeChips) {
        c.setAttribute("aria-pressed", c === chip ? "true" : "false");
      }
    });
  }

  const copyText = async (text, feedbackEl, okMsg) => {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      if (feedbackEl) feedbackEl.textContent = okMsg;
    } catch (err) {
      console.warn("[WeSlack landing] clipboard fallback:", err);
      if (feedbackEl) feedbackEl.textContent = "已选中建议回复，直接按 ⌘C 复制即可";
    }
  };

  const replyEl = document.getElementById("theater-reply-text");
  const feedbackEl = document.getElementById("theater-copy-feedback");
  document.getElementById("theater-copy-btn")?.addEventListener("click", () => {
    void copyText(
      replyEl?.textContent?.trim() ?? "",
      feedbackEl,
      "已装填进剪贴板：切回微信按 ⌘V 回车即发",
    );
  });

  const sidecarBtn = document.getElementById("sidecar-copy-btn");
  sidecarBtn?.addEventListener("click", async () => {
    await copyText(
      replyEl?.textContent?.trim() ?? "",
      null,
      "",
    );
    sidecarBtn.textContent = "已复制 · 切回微信按 ⌘V";
    window.setTimeout(() => {
      sidecarBtn.textContent = "复制并切回微信";
    }, 2000);
  });

  let undone = false;
  const diffCard = document.getElementById("sim-diff-card");
  const diffBadge = document.getElementById("sim-diff-badge");
  const diffStatus = document.getElementById("sim-diff-status");
  const undoBtn = document.getElementById("sim-diff-undo-btn");
  undoBtn?.addEventListener("click", () => {
    undone = !undone;
    diffCard?.classList.toggle("is-undone", undone);
    if (diffBadge) diffBadge.textContent = undone ? "已撤销 · 盯梢与规矩" : "已更新 · 盯梢与规矩";
    if (diffStatus) {
      diffStatus.textContent = undone
        ? "已秒级恢复改动前的大脑规则"
        : "明文存于本机大脑，随时可改可撤";
    }
    undoBtn.textContent = undone ? "重新应用这条规矩" : "撤销这次改动";
  });

  const repoBtn = document.getElementById("copy-repo-btn");
  const repoUrlEl = document.getElementById("repo-url-text");
  repoBtn?.addEventListener("click", async () => {
    const url = repoUrlEl?.textContent?.trim() ?? "";
    if (!url) return;
    try {
      await navigator.clipboard.writeText(url);
      repoBtn.textContent = "已复制地址";
      window.setTimeout(() => {
        repoBtn.textContent = "复制开源地址";
      }, 1800);
    } catch (err) {
      console.warn("[WeSlack landing] repo copy fallback:", err);
    }
  });
})();
