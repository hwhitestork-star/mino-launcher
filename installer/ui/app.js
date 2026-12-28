/* Mino Setup — installer / uninstaller frontend */
(function () {
  "use strict";

  const tauriWin = window.__TAURI__?.window?.getCurrentWindow?.();
  const invoke = window.__TAURI__?.core?.invoke;
  const listen = window.__TAURI__?.event?.listen;

  const $ = (id) => document.getElementById(id);

  const el = {
    titlebarTitle: $("titlebarTitle"),
    winMin: $("winMin"),
    winClose: $("winClose"),

    // install
    screenInstall: $("screenInstall"),
    installTitle: $("installTitle"),
    installVersion: $("installVersion"),
    installedPill: $("installedPill"),
    installDir: $("installDir"),
    browseBtn: $("browseBtn"),
    optDesktop: $("optDesktop"),
    optStartMenu: $("optStartMenu"),
    optDefender: $("optDefender"),
    optLaunch: $("optLaunch"),
    installError: $("installError"),
    installBtn: $("installBtn"),

    // progress
    screenProgress: $("screenProgress"),
    progressTitle: $("progressTitle"),
    progressPercent: $("progressPercent"),
    progressFill: $("progressFill"),
    progressNote: $("progressNote"),
    stepsList: $("stepsList"),

    // done
    screenDone: $("screenDone"),
    doneTitle: $("doneTitle"),
    doneSub: $("doneSub"),
    doneWarnings: $("doneWarnings"),
    launchBtn: $("launchBtn"),
    doneBtn: $("doneBtn"),

    // uninstall
    screenUninstall: $("screenUninstall"),
    uninstallVersion: $("uninstallVersion"),
    uninstallDir: $("uninstallDir"),
    uninstallNote: $("uninstallNote"),
    optRemoveData: $("optRemoveData"),
    optRemoveExcl: $("optRemoveExcl"),
    uninstallError: $("uninstallError"),
    uninstallCancel: $("uninstallCancel"),
    uninstallBtn: $("uninstallBtn"),

    // uninstall progress
    screenUninstallProgress: $("screenUninstallProgress"),
    uninstallProgressText: $("uninstallProgressText"),
    uninstallUacNote: $("uninstallUacNote"),

    // missing
    screenMissing: $("screenMissing"),
    missingClose: $("missingClose"),

    // modal
    confirmModal: $("confirmModal"),
    confirmCancel: $("confirmCancel"),
    confirmOk: $("confirmOk"),
  };

  let info = null;
  let busy = false;
  let lastOutcome = null;
  let lastInstallOptions = null;

  function show(screen) {
    for (const s of [
      el.screenInstall,
      el.screenProgress,
      el.screenDone,
      el.screenUninstall,
      el.screenUninstallProgress,
      el.screenMissing,
    ]) {
      s.hidden = s !== screen;
    }
    $("content").scrollTop = 0;
  }

  function showError(node, message) {
    if (!message) {
      node.hidden = true;
      node.textContent = "";
      return;
    }
    node.textContent = message;
    node.hidden = false;
  }

  async function safeInvoke(cmd, args) {
    if (!invoke) throw new Error("Мост Tauri недоступен");
    return await invoke(cmd, args);
  }

  /* ---------------- Window controls ---------------- */

  el.winMin.addEventListener("click", () => tauriWin?.minimize?.());
  el.winClose.addEventListener("click", () => {
    if (busy) return;
    tauriWin?.close?.();
  });

  /* ---------------- Install ---------------- */

  el.browseBtn.addEventListener("click", async () => {
    if (busy) return;
    try {
      const picked = await safeInvoke("pick_folder", {
        current: el.installDir.value,
        title: "Выберите папку для установки Mino",
      });
      if (picked) el.installDir.value = picked;
    } catch (e) {
      showError(el.installError, "Не удалось открыть выбор папки: " + (e?.message || e));
    }
  });

  function renderSteps(steps) {
    el.stepsList.innerHTML = "";
    for (const step of steps || []) {
      const row = document.createElement("div");
      row.className = "step " + step.state;

      const icon = document.createElement("div");
      icon.className = "step-icon";
      if (step.state === "ok") icon.textContent = "✓";
      else if (step.state === "warn") icon.textContent = "!";
      else if (step.state === "error") icon.textContent = "✕";
      else icon.textContent = "";

      const body = document.createElement("div");
      body.className = "step-body";

      const label = document.createElement("div");
      label.className = "step-label";
      label.textContent = step.label;

      body.appendChild(label);

      if (step.detail) {
        const detail = document.createElement("div");
        detail.className = "step-detail";
        detail.textContent = step.detail;
        body.appendChild(detail);
      }

      row.appendChild(icon);
      row.appendChild(body);
      el.stepsList.appendChild(row);
    }
  }

  function renderProgress(payload) {
    const percent = Math.max(0, Math.min(100, Number(payload?.percent) || 0));
    el.progressPercent.textContent = percent + "%";
    el.progressFill.style.width = percent + "%";
    renderSteps(payload?.steps || []);
  }

  function setBusy(value) {
    busy = value;
    el.installBtn.disabled = value;
    el.browseBtn.disabled = value;
    el.installDir.disabled = value;
    el.uninstallBtn.disabled = value;
    el.uninstallCancel.disabled = value;
    el.winClose.style.opacity = value ? "0.4" : "1";
  }

  async function startInstall() {
    if (busy) return;
    showError(el.installError, "");
    const installDir = el.installDir.value.trim();
    if (!installDir) {
      showError(el.installError, "Укажите папку установки.");
      return;
    }

    lastInstallOptions = {
      installDir,
      desktopShortcut: el.optDesktop.checked,
      startMenuShortcut: el.optStartMenu.checked,
      defenderExclusion: el.optDefender.checked,
      launchAfter: el.optLaunch.checked,
    };

    setBusy(true);
    el.progressTitle.textContent = info?.installed ? "Обновление Mino…" : "Установка Mino…";
    el.progressNote.textContent = lastInstallOptions.defenderExclusion
      ? "Если появится окно контроля учётных записей (UAC) — нажмите «Да». Не закрывайте окно установки."
      : "Не закрывайте окно установки.";
    renderProgress({ percent: 0, steps: [] });
    show(el.screenProgress);

    try {
      const outcome = await safeInvoke("install", { options: lastInstallOptions });
      lastOutcome = outcome;
      setBusy(false);
      renderDone(outcome);
    } catch (e) {
      setBusy(false);
      show(el.screenInstall);
      showError(el.installError, String(e?.message || e));
    }
  }

  function renderDone(outcome) {
    const launched = !!outcome.launched;
    el.doneTitle.textContent = launched ? "Mino установлен и запущен!" : "Mino установлен!";
    el.doneSub.textContent = "Версия v" + (info?.version || "") + " · " + outcome.installDir;

    const warnings = outcome.warnings || [];
    if (warnings.length) {
      el.doneWarnings.textContent = "Обратите внимание:\n• " + warnings.join("\n• ");
      el.doneWarnings.hidden = false;
    } else {
      el.doneWarnings.hidden = true;
      el.doneWarnings.textContent = "";
    }

    // Show "Запустить Mino" whenever the launcher was not started yet
    // (either the option was unchecked or launching failed).
    el.launchBtn.hidden = launched;
    el.launchBtn.disabled = false;
    el.launchBtn.textContent = "Запустить Mino";
    show(el.screenDone);
  }

  el.installBtn.addEventListener("click", startInstall);

  el.launchBtn.addEventListener("click", async () => {
    if (busy) return;
    const dir = lastOutcome?.installDir || el.installDir.value.trim();
    try {
      await safeInvoke("launch_app", { installDir: dir });
      el.doneTitle.textContent = "Mino запущен!";
      el.launchBtn.disabled = true;
      el.launchBtn.textContent = "Mino запущен";
    } catch (e) {
      el.doneWarnings.textContent = String(e?.message || e);
      el.doneWarnings.hidden = false;
    }
  });

  el.doneBtn.addEventListener("click", () => {
    tauriWin?.close?.();
  });

  /* ---------------- Uninstall ---------------- */

  function startUninstall() {
    if (busy) return;
    showError(el.uninstallError, "");
    const removeData = el.optRemoveData.checked;
    const removeExclusions = el.optRemoveExcl.checked;

    busy = true;
    setBusy(true);
    el.uninstallBtn.disabled = true;
    el.uninstallCancel.disabled = true;
    el.uninstallProgressText.textContent = removeData
      ? "Удаляем файлы, ярлыки, реестр и данные."
      : "Удаляем файлы, ярлыки и записи реестра.";
    el.uninstallUacNote.hidden = !removeExclusions;
    show(el.screenUninstallProgress);

    safeInvoke("uninstall_start", { removeData, removeExclusions }).catch((e) => {
      busy = false;
      setBusy(false);
      show(el.screenUninstall);
      showError(el.uninstallError, String(e?.message || e));
    });
  }

  el.uninstallBtn.addEventListener("click", () => {
    if (busy) return;
    if (el.optRemoveData.checked) {
      el.confirmModal.hidden = false;
      return;
    }
    startUninstall();
  });

  el.uninstallCancel.addEventListener("click", () => {
    if (busy) return;
    tauriWin?.close?.();
  });

  el.confirmCancel.addEventListener("click", () => {
    el.confirmModal.hidden = true;
  });

  el.confirmOk.addEventListener("click", () => {
    el.confirmModal.hidden = true;
    startUninstall();
  });

  el.missingClose.addEventListener("click", () => tauriWin?.close?.());

  /* ---------------- Init ---------------- */

  async function init() {
    try {
      info = await safeInvoke("setup_info");
    } catch (e) {
      document.body.innerHTML =
        '<pre style="padding:24px;color:#fecaca;white-space:pre-wrap">Не удалось запустить установщик: ' +
        String(e?.message || e) +
        "</pre>";
      return;
    }

    if (info.mode === "uninstall") {
      document.title = "Удаление Mino";
      el.titlebarTitle.textContent = "Удаление Mino";
      if (!info.installed) {
        show(el.screenMissing);
        return;
      }
      el.uninstallVersion.textContent = "v" + (info.installedVersion || info.version || "");
      el.uninstallDir.textContent = info.installDir;
      el.uninstallNote.textContent = info.appRunning
        ? "Mino сейчас запущен — закройте его перед удалением."
        : "";
      show(el.screenUninstall);
      return;
    }

    document.title = "Установка Mino";
    el.titlebarTitle.textContent = "Установка Mino";
    el.installVersion.textContent = "v" + info.version;
    el.installDir.value = info.installDir || "";

    if (info.installed) {
      const same = info.installedVersion === info.version;
      const noVer = !info.installedVersion;
      el.installTitle.textContent = same || noVer ? "Переустановка Mino" : "Обновление Mino";
      el.installedPill.textContent = same
        ? "Уже установлен v" + info.installedVersion
        : noVer
          ? "Mino уже установлен · v" + info.version
          : "Установлен v" + info.installedVersion + " → v" + info.version;
      el.installedPill.className = "pill " + (same ? "pill-same" : "pill-installed");
      el.installedPill.hidden = false;
      el.installBtn.textContent = noVer ? "Переустановить" : same ? "Переустановить" : "Обновить";
    } else {
      el.installTitle.textContent = "Установка Mino";
      el.installBtn.textContent = "Установить";
    }
    show(el.screenInstall);
  }

  if (listen) {
    listen("install-progress", (event) => {
      renderProgress(event.payload);
    }).catch(() => {});
  }

  init();
})();
