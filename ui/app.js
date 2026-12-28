// Tauri v2 global API helpers
const tauriWin = window.__TAURI__?.window?.getCurrentWindow?.();
const tauriInvoke = window.__TAURI__?.core?.invoke;
const tauriListen = window.__TAURI__?.event?.listen;

const LOGO_DATA_URI = "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 40'><path d='M20 3L35 11.5V28.5L20 37L5 28.5V11.5L20 3Z' fill='%239333EA'/><path d='M20 3L35 11.5L20 20L5 11.5L20 3Z' fill='%23A855F7' fill-opacity='0.7'/><path d='M20 20V37L35 28.5V11.5L20 20Z' fill='%235B21B6' fill-opacity='0.85'/></svg>";

const state = {
  username: "Hevik",
  customUuid: null,
  selectedVersion: "1.21.4",
  accountType: "offline",
  skinName: "Hevik",
  ramMb: 4096,
  fullscreen: false,
  closeOnLaunch: false,
  jvmArgs: "-XX:+UseG1GC",
  onboardingDone: false,
  gameRunning: false,
  activeTab: "home",
  versionFilter: "all",
  versionSearch: "",
  versions: [
    { id: "1.21.4", vtype: "release", badge: "Релиз", desc: "Официальный релиз Minecraft" },
  ],
  installedVersions: new Set(),
  latestRelease: "1.21.4",
  modrinthCache: {
    mod: [],
    modpack: [],
    resourcepack: [],
    shader: [],
  },
  modSource: "all",
  skinState: null,
  skinCatalog: [],
  skinTotal: 0,
  skinPage: 0,
  skinPages: 0,
  skinQuery: "",
  skinSort: "popular",
  skinArms: "",
  skinReqId: 0,
  searchTimers: {},
  dlTimer: null,
  dlPaused: false,
  dlProgress: 0,
  forgeInstalling: false,
  tourStep: 0,
  // Online tab (Radmin VPN / local server)
  onlineTimer: null,
  onlineStatus: null,
  onlineStarting: false,
  onlineJoining: false,
  onlineDefaultsDone: false,
  // Self-update
  currentVersion: "",
  autoUpdate: true,
  updateInfo: null,
  updateChecking: false,
  updateInstalling: false,
  updateRestarting: false,
  updateError: "",
  updateProgress: 0,
  updateDownloadedMb: 0,
  updateTotalMb: 0,
  updateDismissed: null,
};

const TOUR_STEPS = [
  {
    selector: "#navMenu",
    title: "Навигация лаунчера",
    desc: "Здесь находятся все разделы: Главная, Онлайн (игра с друзьями через Radmin VPN), версии, моды, модпаки, ресурс-паки, шейдеры, скины и настройки.",
    pos: "right",
  },
  {
    selector: ".fav-version-box",
    title: "Выбор версии игры",
    desc: "Выбирай любую официальную версию Minecraft — от классических до самых новых.",
    pos: "left",
  },
  {
    selector: "#playBtn",
    title: "Быстрый запуск без лишних окон",
    desc: "Нажми «Играть» — лаунчер подготовит всё нужное и запустит игру напрямую из Mino.",
    pos: "bottom",
  },
  {
    selector: ".profile-card",
    title: "Твой личный профиль",
    desc: "Никнейм, скин, выбранная версия и настройки автоматически сохраняются у тебя на ПК.",
    pos: "left",
  },
  {
    selector: ".download-bar",
    title: "Панель загрузок и статуса",
    desc: "Здесь отображается реальный прогресс скачивания модов, модпаков, шейдеров и ресурс-паков.",
    pos: "top",
  },
];

function showToast(msg) {
  const container = document.getElementById("toastContainer");
  const el = document.createElement("div");
  el.className = "toast";
  el.textContent = msg;
  container.appendChild(el);
  setTimeout(() => el.remove(), 3200);
}

function escapeHtml(v) {
  return String(v ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

function formatDownloads(num) {
  if (num >= 1_000_000) return `${(num / 1_000_000).toFixed(1)}M`;
  if (num >= 1_000) return `${(num / 1_000).toFixed(0)}K`;
  return String(num || 0);
}

async function persistProfile() {
  const payload = {
    username: state.username,
    custom_uuid: state.customUuid || null,
    selected_version: state.selectedVersion,
    account_type: state.accountType,
    skin_name: state.skinName,
    ram_mb: state.ramMb,
    fullscreen: state.fullscreen,
    close_on_launch: state.closeOnLaunch,
    jvm_args: state.jvmArgs,
    onboarding_done: state.onboardingDone,
  };
  try {
    if (tauriInvoke) {
      await tauriInvoke("save_profile", { profile: payload });
    } else {
      localStorage.setItem("mino_profile", JSON.stringify(payload));
    }
  } catch (err) {
    console.error("Failed to save profile:", err);
  }
}

async function loadSavedProfile() {
  try {
    if (tauriInvoke) {
      const res = await tauriInvoke("load_profile");
      applyLoadedProfile(res.profile);
      return res.exists;
    } else {
      const raw = localStorage.getItem("mino_profile");
      if (raw) {
        applyLoadedProfile(JSON.parse(raw));
        return true;
      }
      return false;
    }
  } catch (err) {
    console.error("Failed to load profile:", err);
    return false;
  }
}

function applyLoadedProfile(p) {
  if (!p) return;
  state.username = p.username || "Hevik";
  state.customUuid = p.custom_uuid || null;
  const ver = p.selected_version || "1.21.4";
  state.selectedVersion = ver.includes("Horizon") ? "1.21.4" : ver;
  state.accountType = p.account_type || "offline";
  state.skinName = p.skin_name || state.username;
  state.ramMb = p.ram_mb || 4096;
  state.fullscreen = Boolean(p.fullscreen);
  state.closeOnLaunch = Boolean(p.close_on_launch);
  state.jvmArgs = p.jvm_args || "-XX:+UseG1GC";
  state.onboardingDone = Boolean(p.onboarding_done);
}

function populateVersionSelects() {
  const selects = [
    document.getElementById("homeVersionSelect"),
    document.getElementById("modalVersionSelect"),
    document.getElementById("welcomeVersionSelect"),
  ];
  // Keep installed modded profiles (Fabric/Forge) + top 45 real releases in dropdowns
  const moddedProfiles = [...state.installedVersions]
    .filter((id) => id.startsWith("fabric-") || isForgeProfile(id))
    .sort()
    .reverse()
    .map((id) => ({ id, vtype: "release" }));
  const optionsList = [...moddedProfiles, ...state.versions.filter((v) => v.vtype === "release").slice(0, 45)];
  selects.forEach((sel) => {
    if (!sel) return;
    sel.innerHTML = optionsList
      .map((v) => `<option value="${v.id}">${v.id}</option>`)
      .join("");
    if ([...sel.options].some((o) => o.value === state.selectedVersion)) {
      sel.value = state.selectedVersion;
    }
  });
}

async function refreshInstalledVersions() {
  if (!tauriInvoke) return;
  try {
    const list = await tauriInvoke("list_installed_versions");
    state.installedVersions = new Set(list || []);
    const fcCount = document.getElementById("fcInstalledCount");
    if (fcCount) fcCount.textContent = String(state.installedVersions.size);
    if (state.activeTab === "versions") renderVersions();
  } catch (err) {
    console.error("Failed to list installed versions:", err);
  }
}

async function loadRealVersions(notify = false) {
  if (!tauriInvoke) return;
  try {
    await refreshInstalledVersions();
    const res = await tauriInvoke("fetch_minecraft_versions");
    if (res && Array.isArray(res.versions)) {
      state.versions = res.versions;
      state.latestRelease = res.latest_release || state.latestRelease;
      populateVersionSelects();
      syncUserAndVersionUI();
      if (state.activeTab === "versions") renderVersions();
      if (notify) showToast(`Загружено ${state.versions.length} версий (скачано: ${state.installedVersions.size})`);
    }
  } catch (err) {
    console.error("Mojang API error:", err);
    if (notify) showToast(`Ошибка загрузки версий: ${err}`);
  }
}

async function loadModrinthCategory(projectType, query = "") {
  const map = {
    mod: "modsCatalog",
    modpack: "modpacksCatalog",
    resourcepack: "rpCatalog",
    shader: "shadersCatalog",
  };
  const container = document.getElementById(map[projectType]);
  if (!container) return;

  // Mods tab can query multiple open catalogues (combined); the
  // other tabs keep using Modrinth.
  const source = (projectType === "mod" || projectType === "modpack") ? state.modSource : "modrinth";
  const sourceLabel = source === "all" ? "Оба источника" : "Один источник";
  container.innerHTML = `<div class="muted-small">Поиск для ${escapeHtml(state.selectedVersion)} (${sourceLabel})...</div>`;
  try {
    const hits = tauriInvoke
      ? await tauriInvoke("search_projects", {
          source,
          projectType,
          query,
          gameVersion: state.selectedVersion,
          limit: 18,
        })
      : [];
    state.modrinthCache[projectType] = hits;
    renderModrinthGrid(projectType, hits);
  } catch (err) {
    container.innerHTML = `<div class="muted-small">Ошибка API (${sourceLabel}): ${escapeHtml(err)}</div>`;
  }
}

function renderModrinthGrid(projectType, hits) {
  const map = {
    mod: "modsCatalog",
    modpack: "modpacksCatalog",
    resourcepack: "rpCatalog",
    shader: "shadersCatalog",
  };
  const container = document.getElementById(map[projectType]);
  if (!container) return;

  if (!hits.length) {
    container.innerHTML = `<div class="muted-small">Ничего не найдено.</div>`;
    return;
  }

  container.innerHTML = hits
    .map((h) => {
      const iconHtml = h.icon_url
        ? `<img class="mod-icon-img" src="${escapeHtml(h.icon_url)}" alt="" loading="lazy" />`
        : `<div class="mod-icon-img" style="display:grid;place-items:center;">📦</div>`;
      const src = h.source === "curseforge" ? "curseforge" : "modrinth";
      const srcLabel = "Источник";
      return `
      <div class="catalog-card">
        <div class="catalog-card-head">
          ${iconHtml}
          <div style="min-width:0;">
            <h4 style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${escapeHtml(h.title)}</h4>
            <div class="muted-small">by ${escapeHtml(h.author)} · ⬇ ${formatDownloads(h.downloads)}</div>
            <div class="muted-small" style="margin-top:3px;"><span class="source-badge">${srcLabel}</span></div>
          </div>
        </div>
        <p style="display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;">${escapeHtml(h.description)}</p>
        <button class="btn-card" data-dl-id="${escapeHtml(h.project_id)}" data-dl-type="${projectType}" data-dl-source="${src}" data-dl-title="${escapeHtml(h.title)}">
          Скачать и установить
        </button>
      </div>`;
    })
    .join("");

  container.querySelectorAll("[data-dl-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const projectId = btn.dataset.dlId;
      const pType = btn.dataset.dlType;
      const title = btn.dataset.dlTitle;
      const source = btn.dataset.dlSource || "modrinth";
      btn.disabled = true;
      btn.textContent = "Загрузка...";
      try {
        const saved = await tauriInvoke("download_project", {
          source,
          projectId,
          projectType: pType,
          title,
          gameVersion: state.selectedVersion,
        });
        btn.textContent = "✓ Установлено";
        showToast(`Скачано: ${saved.name} (${saved.size_kb} КБ)`);
        loadLocalFiles(pType);
        checkAndSuggestDependencies(pType);
      } catch (err) {
        btn.disabled = false;
        btn.textContent = "Скачать и установить";
        showToast(`Ошибка скачивания: ${err}`);
      }
    });
  });
}

async function loadLocalFiles(contentType) {
  if (!tauriInvoke) return;
  const map = {
    mod: "localModsWrap",
    modpack: "localModpacksWrap",
    resourcepack: "localRpWrap",
    shader: "localShadersWrap",
    skin: "localSkinsWrap",
  };
  const wrap = document.getElementById(map[contentType]);
  if (!wrap) return;

  try {
    const items = await tauriInvoke("list_local_content", { contentType });
    if (!items.length) {
      wrap.innerHTML = "";
      return;
    }
    wrap.innerHTML = items
      .map(
        (it) => `
      <div class="local-chip">
        <span>📁 ${escapeHtml(it.name)} (${it.size_kb} КБ)</span>
        ${contentType === "skin" ? `<button title="Применить скин" data-apply-local-skin="${escapeHtml(it.name)}">✓</button>` : ""}
        <button title="Удалить" data-del-type="${contentType}" data-del-name="${escapeHtml(it.name)}">✕</button>
      </div>`
      )
      .join("");

    wrap.querySelectorAll("[data-del-name]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        await tauriInvoke("delete_local_file", {
          contentType: btn.dataset.delType,
          filename: btn.dataset.delName,
        });
        showToast(`Удалено: ${btn.dataset.delName}`);
        loadLocalFiles(contentType);
      });
    });

    wrap.querySelectorAll("[data-apply-local-skin]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        try {
          const st = await tauriInvoke("apply_local_skin", {
            filename: btn.dataset.applyLocalSkin,
            username: state.username,
          });
          await onSkinApplied(st);
        } catch (err) {
          showToast(`Не удалось применить скин: ${err}`);
        }
      });
    });
  } catch (err) {
    console.error("Local list error:", err);
  }
}

async function handleImportLocal(contentType) {
  if (!tauriInvoke) return;
  try {
    const res = await tauriInvoke("import_local_file", { contentType });
    if (res) {
      showToast(`Добавлено: ${res.name} (${res.size_kb} КБ)`);
      loadLocalFiles(contentType);
    }
  } catch (err) {
    showToast(`Ошибка импорта: ${err}`);
  }
}

async function loadHomePopularFromModrinth() {
  if (!tauriInvoke) return;
  if (!document.getElementById("popularModsList") || !document.getElementById("popularShadersList")) return;
  try {
    const [mods, shaders] = await Promise.all([
      tauriInvoke("search_projects", { source: "all", projectType: "mod", query: "", limit: 3 }),
      tauriInvoke("search_projects", { source: "all", projectType: "shader", query: "", limit: 3 }),
    ]);

    const modsEl = document.getElementById("popularModsList");
    modsEl.innerHTML = mods
      .map((m) => {
        const src = "";
        return `
      <div class="mini-card" data-home-dl="${escapeHtml(m.project_id)}" data-home-type="mod" data-home-source="${m.source || "modrinth"}" data-home-title="${escapeHtml(m.title)}">
        <div class="mini-thumb">${m.icon_url ? `<img src="${escapeHtml(m.icon_url)}" alt="" />` : "🧩"}</div>
        <div class="mini-title">${escapeHtml(m.title)}</div>
        <div class="mini-meta"><span>${src}</span><span>⬇ ${formatDownloads(m.downloads)}</span></div>
      </div>`;
      })
      .join("");

    const shadersEl = document.getElementById("popularShadersList");
    shadersEl.innerHTML = shaders
      .map((s) => {
        const src = "";
        return `
      <div class="mini-card" data-home-dl="${escapeHtml(s.project_id)}" data-home-type="shader" data-home-source="${s.source || "modrinth"}" data-home-title="${escapeHtml(s.title)}">
        <div class="mini-thumb">${s.icon_url ? `<img src="${escapeHtml(s.icon_url)}" alt="" />` : "✨"}</div>
        <div class="mini-title">${escapeHtml(s.title)}</div>
        <div class="mini-meta"><span>${src}</span><span>⬇ ${formatDownloads(s.downloads)}</span></div>
      </div>`;
      })
      .join("");

    document.querySelectorAll("[data-home-dl]").forEach((card) => {
      card.addEventListener("click", async () => {
        try {
          const saved = await tauriInvoke("download_project", {
            source: card.dataset.homeSource || "modrinth",
            projectId: card.dataset.homeDl,
            projectType: card.dataset.homeType,
            title: card.dataset.homeTitle,
          });
          showToast(`Установлено: ${saved.name}`);
        } catch (err) {
          showToast(`Ошибка: ${err}`);
        }
      });
    });
  } catch (err) {
    console.error("Home popular error:", err);
  }
}

function skinPreviewInfo() {
  const st = state.skinState;
  if (st && st.preview_url) return st.preview_url;
  return `https://mc-heads.net/body/${encodeURIComponent(state.username)}/140`;
}

function renderSkinsTab() {
  const img = document.getElementById("skinBodyImg");
  if (!img) return;
  const st = state.skinState;
  const src = skinPreviewInfo();
  img.src = src;
  img.classList.toggle("is-texture", src.startsWith("data:"));
  img.alt = st ? st.name : state.skinName || state.username;

  const nameEl = document.getElementById("skinCurrentName");
  const statusEl = document.getElementById("skinStatusText");
  if (st) {
    const modelLabel = (st.model || "classic") === "slim" ? "Slim" : "Classic";
    nameEl.textContent = `Скин: ${st.name} (${modelLabel})`;
    const sameUser = (st.applied_to || "").toLowerCase() === (state.username || "").toLowerCase();
    if (!sameUser) {
      statusEl.textContent = `✓ Скин «${st.name}» будет применён к нику ${state.username} при запуске`;
      statusEl.style.color = "#86efac";
    } else if (st.csl_installed) {
      statusEl.textContent = `✓ Применён для ника ${st.applied_to} · CustomSkinLoader установлен`;
      statusEl.style.color = "#86efac";
    } else {
      statusEl.textContent = `✓ Сохранён для ника ${st.applied_to} · CustomSkinLoader установится при запуске`;
      statusEl.style.color = "#86efac";
    }
  } else {
    nameEl.textContent = `Скин: ${state.skinName || state.username}`;
    statusEl.textContent = "Скин не применён — выбери из каталога или загрузи PNG";
    statusEl.style.color = "";
  }
  renderSkinCatalog();
}

function renderSkinCatalog() {
  const grid = document.getElementById("skinsPresets");
  const info = document.getElementById("skinsResultInfo");
  const moreBtn = document.getElementById("skinsMoreBtn");
  if (!grid || !info || !moreBtn) return;

  if (!state.skinCatalog.length) {
    if (!info.textContent) {
      info.textContent = state.skinPage > 0 ? "Ничего не найдено. Попробуй другой запрос." : "Загрузка каталога скинов…";
    }
    grid.innerHTML = "";
    moreBtn.style.display = "none";
    return;
  }

  info.textContent = `Найдено ${state.skinTotal} скинов · страница ${state.skinPage} из ${state.skinPages} · каталог Mosaicary`;
  grid.innerHTML = state.skinCatalog
    .map((it, idx) => {
      const applied = Boolean(state.skinState && state.skinState.skin_id && state.skinState.skin_id === it.id);
      const arms = (it.arms || "classic").toLowerCase() === "slim" ? "Slim" : "Classic";
      return `
      <div class="skin-card">
        <div class="skin-card-img-wrap">
          <img src="${escapeHtml(it.preview_url || it.png_url)}" alt="${escapeHtml(it.name)}" loading="lazy" />
        </div>
        <h4 title="${escapeHtml(it.name)}">${escapeHtml(it.name)}</h4>
        <div class="skin-card-meta">
          <span style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">${escapeHtml(it.author || "Mosaicary")}</span>
          <span class="skin-arms-badge">${arms}</span>
        </div>
        <div class="skin-card-meta">
          <span>⬇ ${formatDownloads(it.downloads)}</span>
          <span>♥ ${formatDownloads(it.likes || 0)}</span>
        </div>
        <button class="btn-card" data-apply-skin="${idx}" ${applied ? "disabled" : ""}>${applied ? "✓ Применён" : "Применить"}</button>
      </div>`;
    })
    .join("");

  if (state.skinPage < state.skinPages) {
    moreBtn.style.display = "inline-block";
    moreBtn.disabled = false;
    moreBtn.textContent = `Показать ещё (стр. ${state.skinPage + 1} из ${state.skinPages})`;
  } else {
    moreBtn.style.display = "none";
  }
}

async function loadSkinState() {
  if (!tauriInvoke) return;
  try {
    state.skinState = (await tauriInvoke("get_skin_state")) || null;
    if (state.skinState && state.skinState.name) {
      state.skinName = state.skinState.name;
    }
  } catch (err) {
    console.error("Skin state error:", err);
  }
}

async function loadSkinsCatalog(reset = false) {
  const grid = document.getElementById("skinsPresets");
  const info = document.getElementById("skinsResultInfo");
  const moreBtn = document.getElementById("skinsMoreBtn");
  if (!tauriInvoke || !grid || !info || !moreBtn) return;

  if (reset) {
    state.skinReqId += 1;
    state.skinCatalog = [];
    state.skinTotal = 0;
    state.skinPage = 0;
    state.skinPages = 0;
    info.textContent = "Загрузка каталога скинов…";
    grid.innerHTML = "";
    moreBtn.style.display = "none";
  }
  const reqId = state.skinReqId;
  const nextPage = reset ? 1 : state.skinPage + 1;
  try {
    const res = await tauriInvoke("search_skins", {
      query: state.skinQuery,
      page: nextPage,
      sort: state.skinSort,
      arms: state.skinArms || null,
    });
    if (reqId !== state.skinReqId) return;
    const items = (res && res.items) || [];
    state.skinCatalog = reset ? items : state.skinCatalog.concat(items);
    state.skinTotal = res.total || 0;
    state.skinPage = res.page || nextPage;
    state.skinPages = res.pages || 0;
    if (!items.length) {
      info.textContent = reset
        ? "Ничего не найдено. Попробуй изменить запрос или фильтры."
        : `Найдено ${state.skinTotal} скинов · это все результаты`;
      if (reset) grid.innerHTML = "";
      moreBtn.style.display = "none";
      return;
    }
    renderSkinCatalog();
  } catch (err) {
    if (reqId !== state.skinReqId) return;
    if (reset) {
      info.textContent = `Ошибка каталога скинов: ${err}`;
      grid.innerHTML = "";
      moreBtn.style.display = "none";
    } else {
      moreBtn.disabled = false;
      moreBtn.textContent = "Повторить загрузку";
      showToast(`Ошибка каталога скинов: ${err}`);
    }
  }
}

async function onSkinApplied(st) {
  state.skinState = st || null;
  if (st && st.name) state.skinName = st.name;
  await persistProfile();
  renderSkinsTab();
  if (st) {
    showToast(
      st.csl_installed
        ? `Скин «${st.name}» применён! Он загрузится в игре через CustomSkinLoader.`
        : `Скин «${st.name}» сохранён. CustomSkinLoader установится при запуске игры.`
    );
  }
}

async function applyCatalogSkin(item, btn) {
  if (!tauriInvoke) return;
  const oldText = btn.textContent;
  btn.disabled = true;
  btn.textContent = "Применение...";
  try {
    const st = await tauriInvoke("apply_skin", {
      url: item.png_url,
      name: item.name,
      model: item.arms || "classic",
      source: "Mosaicary",
      previewUrl: item.preview_url || null,
      username: state.username,
      skinId: item.id || null,
    });
    await onSkinApplied(st);
  } catch (err) {
    btn.disabled = false;
    btn.textContent = oldText;
    showToast(`Не удалось применить скин: ${err}`);
  }
}

async function applySkinByNick() {
  if (!tauriInvoke) return;
  const input = document.getElementById("skinNickInput");
  const btn = document.getElementById("applySkinNickBtn");
  const nick = input.value.trim();
  if (!nick) {
    showToast("Введи ник игрока");
    return;
  }
  btn.disabled = true;
  btn.textContent = "Поиск...";
  try {
    const r = await tauriInvoke("resolve_skin_nick", { nick });
    const st = await tauriInvoke("apply_skin", {
      url: r.skin_url,
      name: r.name,
      model: r.model || "classic",
      source: `Игрок (${r.source || "Mojang"})`,
      previewUrl: r.preview_url || null,
      username: state.username,
      skinId: null,
    });
    input.value = "";
    await onSkinApplied(st);
  } catch (err) {
    showToast(`Скин по нику не найден: ${err}`);
  } finally {
    btn.disabled = false;
    btn.textContent = "Найти";
  }
}

async function handleSkinUpload() {
  if (!tauriInvoke) return;
  try {
    const res = await tauriInvoke("import_local_file", { contentType: "skin" });
    if (!res) return;
    loadLocalFiles("skin");
    const st = await tauriInvoke("apply_local_skin", {
      filename: res.name,
      username: state.username,
    });
    await onSkinApplied(st);
  } catch (err) {
    showToast(`Ошибка загрузки скина: ${err}`);
  }
}

function switchTab(tabId) {
  state.activeTab = tabId;
  document.querySelectorAll(".nav-item").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.tab === tabId);
  });
  document.querySelectorAll(".tab-view").forEach((view) => {
    view.classList.toggle("active", view.id === `tab-${tabId}`);
  });

  if (tabId === "versions") renderVersions();
  if (tabId === "mods") {
    loadLocalFiles("mod");
    if (!state.modrinthCache.mod.length) loadModrinthCategory("mod", "");
  }
  if (tabId === "modpacks") {
    loadLocalFiles("modpack");
    if (!state.modrinthCache.modpack.length) loadModrinthCategory("modpack", "");
  }
  if (tabId === "resourcepacks") {
    loadLocalFiles("resourcepack");
    if (!state.modrinthCache.resourcepack.length) loadModrinthCategory("resourcepack", "");
  }
  if (tabId === "shaders") {
    loadLocalFiles("shader");
    if (!state.modrinthCache.shader.length) loadModrinthCategory("shader", "");
  }
  if (tabId === "skins") {
    renderSkinsTab();
    loadLocalFiles("skin");
    loadSkinState().then(() => renderSkinsTab());
    if (!state.skinCatalog.length) loadSkinsCatalog(true);
  }
  if (tabId === "online") {
    startOnlinePolling();
  } else {
    stopOnlinePolling();
  }
}

function syncUserAndVersionUI() {
  const initial = (state.username[0] || "H").toUpperCase();
  document.getElementById("topUsername").textContent = state.username;
  document.getElementById("heroUsername").textContent = state.username;
  var _ta = document.getElementById("topAvatar");
  if (_ta && _ta.tagName === "IMG") { _ta.src = LOGO_DATA_URI; } else { _ta.textContent = initial; }
  var _ha = document.getElementById("heroAvatar");
  if (_ha && _ha.tagName === "IMG") { _ha.src = LOGO_DATA_URI; } else { _ha.textContent = initial; }
  document.getElementById("profileNameInput").value = state.username;
  document.getElementById("modalNameInput").value = state.username;
  document.getElementById("profileUuidInput").value = state.customUuid || "Авто (Offline UUID)";
  document.getElementById("accountTypeSelect").value = state.accountType;

  document.getElementById("ramSlider").value = state.ramMb;
  document.getElementById("ramValueLabel").textContent = `${state.ramMb} МБ`;
  const heroRam = document.getElementById("heroRamStat");
  if (heroRam) heroRam.textContent = `ОЗУ: ${(state.ramMb / 1024).toFixed(1)} ГБ`;
  document.getElementById("fullscreenToggle").checked = state.fullscreen;
  document.getElementById("closeOnLaunchToggle").checked = state.closeOnLaunch;
  document.getElementById("jvmArgsInput").value = state.jvmArgs;

  document.getElementById("topSelectedVersion").textContent = state.selectedVersion;
  const homeSel = document.getElementById("homeVersionSelect");
  if ([...homeSel.options].some((o) => o.value === state.selectedVersion)) {
    homeSel.value = state.selectedVersion;
  }
  const modalSel = document.getElementById("modalVersionSelect");
  if ([...modalSel.options].some((o) => o.value === state.selectedVersion)) {
    modalSel.value = state.selectedVersion;
  }

  if (!state.dlTimer && !state.gameRunning) {
    document.getElementById("dlTitle").textContent = `Готов к запуску · ${state.selectedVersion}`;
  }
  if (state.activeTab === "online") refreshOnlineStatus();
}

function updateGameRunningUI(running, versionName) {
  state.gameRunning = running;
  const playBtn = document.getElementById("playBtn");
  const btnText = document.getElementById("playBtnText");
  const playTri = playBtn.querySelector(".play-triangle");
  if (running) {
    playBtn.disabled = true;
    playBtn.style.opacity = "0.75";
    playBtn.style.cursor = "not-allowed";
    if (playTri) playTri.textContent = "🟢";
    btnText.textContent = "Запущено";
    document.getElementById("dlTitle").textContent = `🟢 Игра запущена · ${versionName || state.selectedVersion}`;
    document.getElementById("dlStats").textContent = `Ник: ${state.username}`;
    document.getElementById("dlProgressFill").style.width = "100%";
  } else {
    playBtn.disabled = false;
    playBtn.style.opacity = "1";
    playBtn.style.cursor = "pointer";
    if (playTri) playTri.textContent = "▶";
    btnText.textContent = "Играть";
    document.getElementById("dlTitle").textContent = `Готов к запуску · ${state.selectedVersion}`;
    document.getElementById("dlStats").textContent = "100% · Ожидание";
    document.getElementById("dlProgressFill").style.width = "0%";
  }
}

async function checkAndSuggestDependencies(contentType) {
  if (!tauriInvoke) return;
  if (contentType !== "shader" && contentType !== "mod") return;

  try {
    const reqs = await tauriInvoke("check_content_requirements", {
      gameVersion: state.selectedVersion,
    });

    const isShader = contentType === "shader";
    const missingAny = isShader
      ? !reqs.fabric_installed || !reqs.has_fabric_api || !reqs.has_sodium || !reqs.has_iris
      : !reqs.fabric_installed || !reqs.has_fabric_api;

    if (!missingAny && state.selectedVersion.startsWith("fabric-")) {
      return;
    }

    const modal = document.getElementById("depsModal");
    const titleEl = document.getElementById("depsModalTitle");
    const bodyEl = document.getElementById("depsModalBody");
    const footEl = document.getElementById("depsModalFoot");

    titleEl.textContent = isShader
      ? `✨ Для работы шейдеров на ${reqs.base_version}`
      : `🧩 Для работы модов на ${reqs.base_version}`;

    if (!reqs.fabric_supported) {
      bodyEl.innerHTML = `
        <p class="muted-small" style="color:#fca5a5; line-height:1.45;">
          Для версии <strong>${reqs.base_version}</strong> ещё не вышел загрузчик модов (Fabric / Iris).
          Без него обычная ванильная версия не сможет запускать ${isShader ? "шейдеры" : "моды"}.
        </p>
        <p class="muted-small" style="line-height:1.45;">
          Рекомендуем переключиться на <strong>1.21.4</strong> — на ней все моды и шейдеры работают стабильно!
        </p>`;
      footEl.innerHTML = `
        <button class="btn-outline-sm" id="depsCloseBtn" style="width:auto; padding:0 14px;">Закрыть</button>
        <button class="btn-play" id="depsSwitch1214Btn">Переключиться на 1.21.4</button>`;
      modal.classList.add("open");

      document.getElementById("depsCloseBtn").onclick = () => modal.classList.remove("open");
      document.getElementById("depsSwitch1214Btn").onclick = () => {
        state.selectedVersion = "1.21.4";
        invalidateModrinthCache();
        syncUserAndVersionUI();
        persistProfile();
        modal.classList.remove("open");
        showToast("Версия переключена на 1.21.4!");
        if (state.activeTab === "shaders") loadModrinthCategory("shader", "");
        if (state.activeTab === "mods") loadModrinthCategory("mod", "");
      };
      return;
    }

    const rows = [
      { label: `Fabric Loader (${reqs.base_version})`, ok: reqs.fabric_installed },
      { label: "Fabric API", ok: reqs.has_fabric_api },
    ];
    if (isShader) {
      rows.push({ label: "Sodium (движок графики)", ok: reqs.has_sodium });
      rows.push({ label: "Iris Shaders (загрузчик шейдеров)", ok: reqs.has_iris });
    }

    bodyEl.innerHTML = `
      <p class="muted-small">Чтобы ${isShader ? "шейдеры" : "моды"} работали на <strong>${reqs.base_version}</strong>, нужны следующие компоненты:</p>
      <div style="display:flex; flex-direction:column; gap:6px; margin-top:4px;">
        ${rows
          .map(
            (r) => `
          <div class="version-row" style="padding:8px 12px;">
            <span>${r.label}</span>
            <span class="ver-badge ${r.ok ? "installed" : ""}">${r.ok ? "✓ Установлен" : "Не установлен"}</span>
          </div>`
          )
          .join("")}
      </div>`;

    footEl.innerHTML = `
      <button class="btn-outline-sm" id="depsCloseBtn" style="width:auto; padding:0 14px;">Позже</button>
      <button class="btn-play" id="depsAutoInstallBtn">⚡ Установить всё нужное</button>`;
    modal.classList.add("open");

    document.getElementById("depsCloseBtn").onclick = () => modal.classList.remove("open");
    document.getElementById("depsAutoInstallBtn").onclick = async () => {
      const btn = document.getElementById("depsAutoInstallBtn");
      btn.disabled = true;
      btn.textContent = "Установка...";
      try {
        if (!reqs.fabric_installed) {
          const fabricId = await tauriInvoke("install_fabric_loader", { gameVersion: reqs.base_version });
          state.selectedVersion = fabricId;
          state.installedVersions.add(fabricId);
        } else {
          state.selectedVersion = `fabric-${reqs.base_version}`;
        }
        if (!reqs.has_fabric_api) {
          await tauriInvoke("download_modrinth_project", {
            projectId: "P7dR8mSH",
            projectType: "mod",
            title: "Fabric API",
            gameVersion: reqs.base_version,
          });
        }
        if (isShader && !reqs.has_sodium) {
          await tauriInvoke("download_modrinth_project", {
            projectId: "AANobbMI",
            projectType: "mod",
            title: "Sodium",
            gameVersion: reqs.base_version,
          });
        }
        if (isShader && !reqs.has_iris) {
          await tauriInvoke("download_modrinth_project", {
            projectId: "YL57xq9U",
            projectType: "mod",
            title: "Iris Shaders",
            gameVersion: reqs.base_version,
          });
        }
        populateVersionSelects();
        syncUserAndVersionUI();
        await persistProfile();
        modal.classList.remove("open");
        showToast(`Всё установлено! Выбран профиль ${state.selectedVersion} — можно нажимать «Играть»!`);
      } catch (err) {
        btn.disabled = false;
        btn.textContent = "⚡ Установить всё нужное";
        showToast(`Ошибка установки: ${err}`);
      }
    };
  } catch (err) {
    console.error("Dependency check error:", err);
  }
}

async function importFromLegacyLauncher() {
  if (!tauriInvoke) return;
  try {
    const acc = await tauriInvoke("import_legacy_account");
    state.username = acc.username;
    state.customUuid = acc.uuid || null;
    state.skinName = acc.username;
    syncUserAndVersionUI();
    await persistProfile();
    showToast(`Аккаунт "${acc.username}" импортирован из Legacy Launcher!`);
  } catch (err) {
    showToast(`Не удалось импортировать: ${err}`);
  }
}

function invalidateModrinthCache() {
  state.modrinthCache = { mod: [], modpack: [], resourcepack: [], shader: [] };
}

function isForgeProfile(id) {
  return /-forge-|-neoforge-/.test(String(id || ""));
}

function forgeBaseVersion(id) {
  return String(id || "")
    .trim()
    .replace(/^fabric-/, "")
    .replace(/^(.+)-forge-.*$/, "$1")
    .replace(/^(.+)-neoforge-.*$/, "$1");
}

function openForgeModal(preferred) {
  const modal = document.getElementById("forgeModal");
  const sel = document.getElementById("forgeVersionSelect");
  const statusEl = document.getElementById("forgeStatusText");
  const btn = document.getElementById("forgeInstallBtn");
  if (!modal || !sel) return;

  const releases = state.versions.filter((v) => v.vtype === "release").map((v) => v.id);
  const wanted = forgeBaseVersion(preferred || state.selectedVersion || state.latestRelease || "");
  const opts = [];
  if (wanted) opts.push(wanted);
  releases.slice(0, 80).forEach((id) => {
    if (!opts.includes(id)) opts.push(id);
  });
  sel.innerHTML = opts.map((id) => `<option value="${escapeHtml(id)}">${escapeHtml(id)}</option>`).join("");
  if (wanted && opts.includes(wanted)) sel.value = wanted;
  else if (state.latestRelease && opts.includes(state.latestRelease)) sel.value = state.latestRelease;

  statusEl.textContent = "Будет установлена рекомендуемая версия Forge (или последняя доступная) для выбранной версии Minecraft.";
  btn.disabled = false;
  btn.textContent = "🔨 Установить Forge";
  if (state.forgeInstalling) {
    btn.disabled = true;
    btn.textContent = "Установка...";
  }
  modal.classList.add("open");
}

async function installForgeFromModal() {
  if (!tauriInvoke || state.forgeInstalling) return;
  const sel = document.getElementById("forgeVersionSelect");
  const statusEl = document.getElementById("forgeStatusText");
  const btn = document.getElementById("forgeInstallBtn");
  const base = sel ? sel.value : "";
  if (!base) {
    showToast("Сначала выбери версию Minecraft");
    return;
  }

  state.forgeInstalling = true;
  btn.disabled = true;
  btn.textContent = "Установка...";
  statusEl.textContent = `Скачивание и установка Forge для ${base}... Это может занять 1–3 минуты, не закрывай лаунчер.`;
  showToast(`Установка Forge для Minecraft ${base}...`);

  try {
    const forgeId = await tauriInvoke("install_forge_loader", { gameVersion: base });
    state.installedVersions.add(forgeId);
    state.selectedVersion = forgeId;
    invalidateModrinthCache();
    populateVersionSelects();
    syncUserAndVersionUI();
    renderVersions();
    await persistProfile();
    document.getElementById("forgeModal").classList.remove("open");
    showToast(`Forge установлен! Выбран профиль ${forgeId} — можно нажимать «Играть»!`);
  } catch (err) {
    statusEl.textContent = `Ошибка: ${err}`;
    showToast(`Ошибка установки Forge: ${err}`);
  } finally {
    state.forgeInstalling = false;
    btn.disabled = false;
    btn.textContent = "🔨 Установить Forge";
  }
}

function renderVersions() {
  const el = document.getElementById("versionsList");
  const q = state.versionSearch.toLowerCase();

  // Installed Fabric/Forge profiles are not part of Mojang's manifest, but they
  // must still be visible/selectable/deletable in the Versions tab.
  const customProfiles = [...state.installedVersions]
    .filter((id) => id.startsWith("fabric-") || isForgeProfile(id))
    .filter((id) => id.toLowerCase().includes(q))
    .filter((id) => state.versionFilter === "all" || state.versionFilter === "installed")
    .sort()
    .reverse()
    .map((id) => ({
      id,
      vtype: "modded",
      badge: id.startsWith("fabric-") ? "Fabric" : "Forge",
      desc: "Профиль с загрузчиком модов · готов к запуску",
      custom: true,
    }));

  const manifestMatches = state.versions
    .filter((v) => {
      const isInst = state.installedVersions.has(v.id);
      const matchFilter =
        state.versionFilter === "all" ||
        (state.versionFilter === "installed" ? isInst : v.vtype === state.versionFilter);
      const matchSearch = v.id.toLowerCase().includes(q);
      return matchFilter && matchSearch;
    })
    .slice(0, 120);

  const filtered = [...customProfiles, ...manifestMatches];
  if (!filtered.length) {
    el.innerHTML = `<div class="muted-small">Нет версий по этому фильтру.</div>`;
    return;
  }

  el.innerHTML = filtered
    .map((v) => {
      const isSelected = v.id === state.selectedVersion;
      const isInst = v.custom || state.installedVersions.has(v.id);
      const forgeBtn =
        !v.custom && v.vtype === "release"
          ? `<button class="btn-card" data-install-forge="${v.id}" title="Установить Forge для ${v.id}">🔨 Forge</button>`
          : "";
      return `
      <div class="version-row ${isSelected ? "selected" : ""}">
        <div class="ver-info">
          <span class="ver-badge">${v.badge}</span>
          ${isInst ? `<span class="ver-badge installed">✓ Скачана</span>` : ""}
          <div>
            <strong>${v.id}</strong>
            <div class="muted-small">${isInst ? (v.custom ? v.desc : "Готова к запуску без скачивания") : v.desc}</div>
          </div>
        </div>
        <div style="display:flex; gap:8px; align-items:center;">
          ${forgeBtn}
          ${isInst ? `<button class="btn-danger-sm" data-del-ver="${v.id}" title="Удалить версию с ПК">🗑 Удалить</button>` : ""}
          <button class="btn-card" data-select-ver="${v.id}">
            ${isSelected ? "✓ Выбрана" : "Выбрать"}
          </button>
        </div>
      </div>`;
    })
    .join("");

  el.querySelectorAll("[data-install-forge]").forEach((btn) => {
    btn.addEventListener("click", () => openForgeModal(btn.dataset.installForge));
  });

  el.querySelectorAll("[data-select-ver]").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.selectedVersion = btn.dataset.selectVer;
      invalidateModrinthCache();
      syncUserAndVersionUI();
      renderVersions();
      persistProfile();
      showToast(`Выбрана версия: ${state.selectedVersion} (контент под неё обновлён)`);
    });
  });

  el.querySelectorAll("[data-del-ver]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const ver = btn.dataset.delVer;
      try {
        await tauriInvoke("delete_installed_version", { versionId: ver });
        state.installedVersions.delete(ver);
        renderVersions();
        showToast(`Версия ${ver} удалена с ПК`);
      } catch (err) {
        showToast(`Ошибка удаления: ${err}`);
      }
    });
  });
}

function startSimulatedTask(label, onDone) {
  if (state.dlTimer) clearInterval(state.dlTimer);
  state.dlPaused = false;
  state.dlProgress = 0;
  document.getElementById("dlPauseBtn").textContent = "⏸";
  document.getElementById("dlTitle").textContent = label;
  const fill = document.getElementById("dlProgressFill");
  const stats = document.getElementById("dlStats");
  fill.style.width = "0%";
  stats.textContent = "0% · Подготовка...";

  state.dlTimer = setInterval(() => {
    if (state.dlPaused) return;
    state.dlProgress += 12;
    if (state.dlProgress >= 100) {
      state.dlProgress = 100;
      clearInterval(state.dlTimer);
      state.dlTimer = null;
      fill.style.width = "100%";
      stats.textContent = "100% · Готово";
      if (onDone) onDone();
    } else {
      fill.style.width = `${state.dlProgress}%`;
      stats.textContent = `${state.dlProgress}% · Подготовка...`;
    }
  }, 85);
}

/* Interactive First-Run Tour */
function startTour() {
  switchTab("home");
  state.tourStep = 0;
  document.getElementById("tourOverlay").classList.add("active");
  showTourStep();
}

function showTourStep() {
  const step = TOUR_STEPS[state.tourStep];
  const target = document.querySelector(step.selector);
  if (!target) return finishTour();

  const rect = target.getBoundingClientRect();
  const spot = document.getElementById("tourSpotlight");
  const tip = document.getElementById("tourTooltip");

  const pad = 6;
  spot.style.left = `${rect.left - pad}px`;
  spot.style.top = `${rect.top - pad}px`;
  spot.style.width = `${rect.width + pad * 2}px`;
  spot.style.height = `${rect.height + pad * 2}px`;

  document.getElementById("tourStepBadge").textContent = `Подсказка ${state.tourStep + 1} из ${TOUR_STEPS.length}`;
  document.getElementById("tourTitle").textContent = step.title;
  document.getElementById("tourDesc").textContent = step.desc;
  document.getElementById("tourNextBtn").textContent =
    state.tourStep === TOUR_STEPS.length - 1 ? "Готово ✓" : "Далее →";

  const tipW = 310;
  const tipH = 165;
  let left = rect.left;
  let top = rect.bottom + 14;

  if (step.pos === "right") {
    left = rect.right + 16;
    top = Math.max(60, rect.top + 20);
  } else if (step.pos === "left") {
    left = rect.left - tipW - 16;
    top = Math.max(60, rect.top);
  } else if (step.pos === "top") {
    left = Math.min(window.innerWidth - tipW - 20, rect.left + 40);
    top = rect.top - tipH - 16;
  }

  left = Math.max(16, Math.min(window.innerWidth - tipW - 16, left));
  top = Math.max(16, Math.min(window.innerHeight - tipH - 16, top));

  tip.style.left = `${left}px`;
  tip.style.top = `${top}px`;
}

function finishTour() {
  document.getElementById("tourOverlay").classList.remove("active");
  state.onboardingDone = true;
  persistProfile();
  showToast("Обучение завершено! Приятной игры в Mino.");
}

function wireSearchDebounced(inputId, projectType) {
  const input = document.getElementById(inputId);
  if (!input) return;
  input.addEventListener("input", (e) => {
    clearTimeout(state.searchTimers[projectType]);
    const val = e.target.value;
    state.searchTimers[projectType] = setTimeout(() => {
      loadModrinthCategory(projectType, val);
    }, 350);
  });
}

// ============================================================================
// ONLINE (Radmin VPN / local server) — v1
// ============================================================================
const ONLINE_ACTIVE_STATUSES = ["installing", "starting", "running", "stopping"];
const ONLINE_STATUS_LABELS = {
  stopped: "Остановлен",
  installing: "Установка…",
  starting: "Запуск…",
  running: "Работает",
  stopping: "Остановка…",
  error: "Ошибка",
};
const ONLINE_STATUS_CLASSES = {
  stopped: "idle",
  installing: "busy",
  starting: "busy",
  running: "ok",
  stopping: "busy",
  error: "err",
};

function mcVersionAtLeast120(versionId) {
  const m = String(versionId || "").match(/(\d+)\.(\d+)/);
  if (!m) return false;
  const major = parseInt(m[1], 10);
  const minor = parseInt(m[2], 10);
  return major > 1 || (major === 1 && minor >= 20);
}

async function copyToClipboard(text) {
  const value = String(text || "").trim();
  if (!value) return false;
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(value);
      return true;
    }
  } catch (_) {}
  try {
    const ta = document.createElement("textarea");
    ta.value = value;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch (_) {
    return false;
  }
}

function renderOnlineStatus(st) {
  if (!st) return;
  state.onlineStatus = st;
  const setText = (id, text) => {
    const el = document.getElementById(id);
    if (el) el.textContent = text;
  };

  // --- Network card ---
  setText("onlineRadminIp", st.radmin_ip || "не найден");
  setText("onlineLocalIp", st.local_ip || "не найден");
  setText("onlineHostname", st.hostname || "—");
  const badge = document.getElementById("onlineNetBadge");
  if (badge) {
    if (st.radmin_ip) {
      badge.textContent = `Radmin VPN: ${st.radmin_ip}`;
      badge.classList.add("ok");
    } else {
      badge.textContent = "Radmin VPN не обнаружен";
      badge.classList.remove("ok");
    }
  }
  const hint = document.getElementById("onlineNetHint");
  if (hint) {
    hint.textContent = st.radmin_ip
      ? "Radmin VPN подключён — друзья в вашей сети Radmin смогут зайти по этому IP."
      : "Radmin VPN не найден. Установите Radmin VPN, создайте или подключитесь к сети с другом и нажмите ↻. Без Radmin можно играть по локальной сети (Wi-Fi/кабель) — используйте локальный IP.";
  }

  // --- LAN world ---
  const lanEl = document.getElementById("onlineLanAddress");
  const lanCopy = document.getElementById("onlineLanCopyBtn");
  if (lanEl) {
    if (st.lan_active && st.lan_address) {
      lanEl.textContent = st.lan_address;
      lanEl.classList.add("ready");
    } else {
      lanEl.textContent = st.game_running
        ? "Мир ещё не открыт для сети (Esc → «Открыть для сети»)"
        : "Запустите игру и откройте мир для сети";
      lanEl.classList.remove("ready");
    }
  }
  if (lanCopy) lanCopy.disabled = !(st.lan_active && st.lan_address);

  // --- Dedicated local server ---
  const srv = st.server || { status: "stopped", log: [] };
  const active = ONLINE_ACTIVE_STATUSES.includes(srv.status);
  setText("onlineServerVersion", active && srv.version ? srv.version : state.selectedVersion);

  // Keep the Play button / game status in sync with Rust (also detects a game
  // that was started before the launcher was reopened).
  if (typeof st.game_running === "boolean" && st.game_running !== state.gameRunning) {
    updateGameRunningUI(st.game_running, active && srv.version ? srv.version : state.selectedVersion);
  }

  const statusEl = document.getElementById("onlineServerStatus");
  const tagEl = document.getElementById("onlineServerTag");
  const startBtn = document.getElementById("onlineServerStartBtn");
  const stopBtn = document.getElementById("onlineServerStopBtn");
  const joinBtn = document.getElementById("onlineServerJoinBtn");
  const srvAddrEl = document.getElementById("onlineServerAddress");
  const srvCopy = document.getElementById("onlineServerCopyBtn");

  const statusText =
    {
      stopped: "Сервер остановлен",
      installing: "Подготовка и установка сервера… (скачивание файлов, для Forge это может занять несколько минут)",
      starting: "Сервер запускается, ожидаем готовности…",
      running: "🟢 Сервер работает — друзья могут подключаться",
      stopping: "Остановка сервера…",
      error: srv.error ? `⚠ ${srv.error}` : "⚠ Ошибка запуска сервера",
    }[srv.status] || srv.status;
  const statusClass = ONLINE_STATUS_CLASSES[srv.status] || "idle";
  if (statusEl) {
    statusEl.textContent = statusText;
    statusEl.className = `online-status-line ${statusClass}`;
  }
  if (tagEl) {
    tagEl.textContent = ONLINE_STATUS_LABELS[srv.status] || srv.status;
    tagEl.className = `online-tag ${statusClass}`;
  }
  if (srvAddrEl) {
    if (srv.status === "running" && st.server_address) {
      srvAddrEl.textContent = st.server_address;
      srvAddrEl.classList.add("ready");
    } else if (active && srv.port) {
      srvAddrEl.textContent = `${st.server_address || `порт ${srv.port}`} (сервер ещё не готов)`;
      srvAddrEl.classList.remove("ready");
    } else {
      srvAddrEl.textContent = "Сервер остановлен";
      srvAddrEl.classList.remove("ready");
    }
  }
  if (srvCopy) srvCopy.disabled = !(srv.status === "running" && st.server_address);
  if (startBtn) startBtn.disabled = active || state.onlineStarting;
  if (stopBtn) stopBtn.disabled = !(srv.status === "starting" || srv.status === "running");
  if (joinBtn) {
    joinBtn.disabled =
      !(srv.status === "running" && st.server_local_address) || state.gameRunning;
  }

  const logEl = document.getElementById("onlineServerLog");
  if (logEl) {
    const lines = Array.isArray(srv.log) ? srv.log : [];
    const text = lines.length ? lines.join("\n") : "Лог сервера появится здесь после запуска.";
    if (logEl.textContent !== text) {
      const stick = logEl.scrollHeight - logEl.scrollTop - logEl.clientHeight < 48;
      logEl.textContent = text;
      if (stick) logEl.scrollTop = logEl.scrollHeight;
    }
  }
}

async function refreshOnlineStatus(force = false) {
  if (!tauriInvoke) return;
  try {
    const st = await tauriInvoke("get_online_status", { force: Boolean(force) });
    renderOnlineStatus(st);
  } catch (err) {
    console.error("Failed to get online status:", err);
  }
}

function ensureOnlineDefaults() {
  if (state.onlineDefaultsDone) return;
  state.onlineDefaultsDone = true;
  const ramInput = document.getElementById("onlineServerRamInput");
  if (ramInput) {
    const gameRam = Number(state.ramMb) || 4096;
    const half = Math.floor(gameRam / 2 / 512) * 512;
    const srvRam = Math.min(Math.max(half, 1024), 6144);
    ramInput.value = String(srvRam);
  }
}

function startOnlinePolling() {
  ensureOnlineDefaults();
  stopOnlinePolling();
  refreshOnlineStatus();
  state.onlineTimer = setInterval(() => {
    if (state.activeTab === "online") refreshOnlineStatus();
  }, 1500);
}

function stopOnlinePolling() {
  if (state.onlineTimer) {
    clearInterval(state.onlineTimer);
    state.onlineTimer = null;
  }
}

async function launchGameAt(versionId, serverAddr) {
  if (!tauriInvoke) return false;
  if (state.gameRunning) {
    showToast("Игра уже запущена! Закрой текущее окно Minecraft.");
    return false;
  }
  const msg = await tauriInvoke("launch_minecraft", {
    versionId,
    username: state.username,
    customUuid: state.customUuid,
    ramMb: state.ramMb,
    fullscreen: state.fullscreen,
    jvmArgs: state.jvmArgs,
    server: serverAddr || null,
    networkOpt: true,
  });
  showToast(msg);
  refreshInstalledVersions();
  updateGameRunningUI(true, versionId);
  if (state.closeOnLaunch) {
    tauriWin?.minimize?.();
  }
  refreshOnlineStatus();
  return true;
}

function wireOnlineEvents() {
  const portInput = document.getElementById("onlinePortInput");
  const maxPlayersInput = document.getElementById("onlineMaxPlayersInput");
  const ramInput = document.getElementById("onlineServerRamInput");
  const motdInput = document.getElementById("onlineMotdInput");
  const joinInput = document.getElementById("onlineJoinAddr");
  if (!portInput || !maxPlayersInput || !ramInput || !motdInput || !joinInput) return;

  document.getElementById("onlineRefreshBtn").addEventListener("click", () => {
    refreshOnlineStatus(true);
    showToast("Сеть и статус сервера обновлены");
  });

  document.getElementById("onlineLanCopyBtn").addEventListener("click", async () => {
    const st = state.onlineStatus;
    const addr = st && st.lan_active ? st.lan_address : "";
    if (!addr) return showToast("Мир ещё не открыт для сети");
    const ok = await copyToClipboard(addr);
    showToast(ok ? `Адрес скопирован: ${addr}` : "Не удалось скопировать адрес");
  });

  document.getElementById("onlineServerCopyBtn").addEventListener("click", async () => {
    const st = state.onlineStatus;
    const srv = st && st.server;
    const addr = srv && srv.status === "running" ? st.server_address : "";
    if (!addr) return showToast("Сервер ещё не запущен");
    const ok = await copyToClipboard(addr);
    showToast(ok ? `Адрес сервера скопирован: ${addr}` : "Не удалось скопировать адрес");
  });

  document.getElementById("onlineFirewallBtn").addEventListener("click", async () => {
    if (!tauriInvoke) return;
    const btn = document.getElementById("onlineFirewallBtn");
    const port = parseInt(portInput.value, 10) || 25565;
    btn.disabled = true;
    const prev = btn.textContent;
    btn.textContent = "⏳ Подтвердите запрос администратора Windows…";
    try {
      const msg = await tauriInvoke("allow_firewall", { port });
      showToast(msg);
    } catch (err) {
      showToast(`Брандмауэр: ${err}`);
    } finally {
      btn.disabled = false;
      btn.textContent = prev;
    }
  });

  document.getElementById("onlineServerStartBtn").addEventListener("click", async () => {
    if (!tauriInvoke || state.onlineStarting) return;
    const port = parseInt(portInput.value, 10);
    const maxPlayers = parseInt(maxPlayersInput.value, 10);
    const ramMb = parseInt(ramInput.value, 10);
    if (!(port >= 1024 && port <= 65535)) return showToast("Порт должен быть от 1024 до 65535");
    if (!(maxPlayers >= 1 && maxPlayers <= 50)) return showToast("Количество игроков: от 1 до 50");
    if (!(ramMb >= 512 && ramMb <= 16384)) return showToast("Память сервера: от 512 до 16384 МБ");
    state.onlineStarting = true;
    const btn = document.getElementById("onlineServerStartBtn");
    btn.disabled = true;
    btn.textContent = "⏳ Подготовка сервера…";
    startOnlinePolling();
    try {
      await tauriInvoke("start_local_server", {
        versionId: state.selectedVersion,
        port,
        maxPlayers,
        ramMb,
        motd: (motdInput.value || "").trim() || "Mino Server",
      });
      showToast("Сервер запущен! Отправьте другу адрес из раздела «Локальный сервер».");
    } catch (err) {
      showToast(`Сервер: ${err}`);
    } finally {
      state.onlineStarting = false;
      btn.textContent = "▶ Запустить сервер";
      refreshOnlineStatus();
    }
  });

  document.getElementById("onlineServerStopBtn").addEventListener("click", async () => {
    if (!tauriInvoke) return;
    const btn = document.getElementById("onlineServerStopBtn");
    btn.disabled = true;
    try {
      await tauriInvoke("stop_local_server");
      showToast("Останавливаем сервер…");
    } catch (err) {
      showToast(`Не удалось остановить сервер: ${err}`);
    }
    refreshOnlineStatus();
  });

  document.getElementById("onlineServerJoinBtn").addEventListener("click", async () => {
    if (!tauriInvoke) return;
    const st = state.onlineStatus;
    const srv = st && st.server;
    if (!srv || srv.status !== "running" || !st.server_local_address) {
      return showToast("Сервер ещё не готов");
    }
    if (state.gameRunning) {
      return showToast("Игра уже запущена! Закрой текущее окно Minecraft.");
    }
    const btn = document.getElementById("onlineServerJoinBtn");
    btn.disabled = true;
    try {
      const addr = st.server_local_address;
      const versionId = srv.version || state.selectedVersion;
      await tauriInvoke("add_server_to_mc", { name: "Мой сервер (Mino)", address: addr });
      const useQuick = mcVersionAtLeast120(versionId);
      const ok = await launchGameAt(versionId, useQuick ? addr : null);
      if (ok) {
        showToast(
          useQuick
            ? `Подключаемся к серверу ${addr}…`
            : "Сервер добавлен в список — зайдите в игру: Сетевая игра → «Мой сервер (Mino)»"
        );
      }
    } catch (err) {
      showToast(`Не удалось запустить игру: ${err}`);
    } finally {
      refreshOnlineStatus();
    }
  });

  document.getElementById("onlineServerFolderBtn").addEventListener("click", async () => {
    if (!tauriInvoke) return;
    try {
      const p = await tauriInvoke("open_local_server_folder", { versionId: state.selectedVersion });
      showToast(`Папка сервера: ${p}`);
    } catch (err) {
      showToast(`Не удалось открыть папку сервера: ${err}`);
    }
  });

  document.getElementById("onlineJoinBtn").addEventListener("click", async () => {
    if (!tauriInvoke || state.onlineJoining) return;
    const raw = (joinInput.value || "").trim();
    if (!raw) return showToast("Введите адрес сервера, например 26.230.197.61:25565");
    if (state.gameRunning) {
      return showToast("Игра уже запущена! Закрой текущее окно Minecraft.");
    }
    const quick = Boolean(document.getElementById("onlineQuickPlayToggle")?.checked);
    const btn = document.getElementById("onlineJoinBtn");
    state.onlineJoining = true;
    btn.disabled = true;
    btn.textContent = "⏳ Подключение…";
    try {
      const addr = await tauriInvoke("add_server_to_mc", { name: "Сервер друга", address: raw });
      const wantQuick = quick && mcVersionAtLeast120(state.selectedVersion);
      const ok = await launchGameAt(state.selectedVersion, wantQuick ? addr : null);
      if (ok) {
        if (wantQuick) {
          showToast(`Подключаемся к ${addr}…`);
        } else if (quick) {
          showToast(
            `Сервер добавлен в список. Зайдите в игру: Сетевая игра → «Сервер друга» (${addr})`
          );
        } else {
          showToast(`Сервер «Сервер друга» (${addr}) добавлен в список серверов Minecraft`);
        }
      }
    } catch (err) {
      showToast(`Не удалось подключиться: ${err}`);
    } finally {
      state.onlineJoining = false;
      btn.disabled = false;
      btn.textContent = "🎮 Подключиться";
      refreshOnlineStatus();
    }
  });

  joinInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") document.getElementById("onlineJoinBtn").click();
  });

  document.getElementById("onlineShortcutBtn").addEventListener("click", async () => {
    if (!tauriInvoke) return;
    try {
      const lnk = await tauriInvoke("create_desktop_shortcut");
      showToast(`Ярлык создан: ${lnk}`);
    } catch (err) {
      showToast(`Не удалось создать ярлык: ${err}`);
    }
  });

  document.getElementById("onlineOpenMcFolderBtn").addEventListener("click", async () => {
    if (!tauriInvoke) return;
    try {
      const p = await tauriInvoke("open_minecraft_folder");
      showToast(`Открыта папка: ${p}`);
    } catch (err) {
      showToast(`Не удалось открыть папку: ${err}`);
    }
  });
}

// ==================== Self-update ====================

const UPDATE_AUTO_KEY = "mino_auto_update";

function loadAutoUpdatePref() {
  try {
    state.autoUpdate = localStorage.getItem(UPDATE_AUTO_KEY) !== "0";
  } catch {
    state.autoUpdate = true;
  }
}

function saveAutoUpdatePref() {
  try {
    localStorage.setItem(UPDATE_AUTO_KEY, state.autoUpdate ? "1" : "0");
  } catch {
    /* ignore */
  }
}

function formatUpdateSize(bytes) {
  if (!bytes || bytes <= 0) return "";
  return `${(bytes / 1048576).toFixed(1)} МБ`;
}

function updateProbeState() {
  const info = state.updateInfo;
  const pct = Math.max(0, Math.min(100, state.updateProgress || 0));
  const dismissed = info && state.updateDismissed === info.latest_version;
  const showBanner = state.updateInstalling || Boolean(info && info.available) && !dismissed;

  let statusText = "Проверка ещё не выполнялась";
  let tagText = "—";
  let tagClass = "idle";

  if (state.updateInstalling) {
    statusText = state.updateRestarting
      ? "Установка и перезапуск лаунчера…"
      : pct >= 100
      ? "Проверка файла и установка…"
      : `Загрузка… ${pct}%`;
    tagText = "Загрузка";
    tagClass = "busy";
  } else if (state.updateChecking) {
    statusText = "Проверка обновлений…";
    tagText = "Проверка…";
    tagClass = "busy";
  } else if (state.updateError) {
    const shortErr = state.updateError.length > 150 ? `${state.updateError.slice(0, 150)}…` : state.updateError;
    statusText = `Ошибка проверки: ${shortErr}`;
    tagText = "Нет связи";
    tagClass = "err";
  } else if (info) {
    if (info.available) {
      statusText = `Доступна версия v${info.latest_version}`;
      tagText = "Доступно";
      tagClass = "available";
    } else {
      statusText = "Установлена последняя версия";
      tagText = "Актуально";
      tagClass = "ok";
    }
  }

  return { info, pct, dismissed, showBanner, statusText, tagText, tagClass };
}

function renderUpdateUI() {
  const u = updateProbeState();
  const info = u.info;
  const curEl = document.getElementById("updateCurrentVersion");
  if (curEl) curEl.textContent = state.currentVersion ? `v${state.currentVersion}` : "—";

  const toggle = document.getElementById("autoUpdateToggle");
  if (toggle) toggle.checked = Boolean(state.autoUpdate);

  // Top banner
  const banner = document.getElementById("updateBanner");
  if (banner) banner.hidden = !u.showBanner;
  if (u.showBanner) {
    const titleEl = document.getElementById("updateBannerTitle");
    const notesEl = document.getElementById("updateBannerNotes");
    const track = document.getElementById("updateBannerTrack");
    const fill = document.getElementById("updateBannerFill");
    const nowBtn = document.getElementById("updateNowBtn");
    const laterBtn = document.getElementById("updateLaterBtn");
    if (state.updateInstalling) {
      const ver = info?.latest_version || "";
      if (titleEl) {
        titleEl.textContent = state.updateRestarting
          ? "Обновление установлено — лаунчер перезапускается…"
          : u.pct >= 100
          ? "Проверка файла и установка…"
          : `Загрузка обновления v${ver}… ${u.pct}%`;
      }
      if (notesEl) {
        notesEl.textContent =
          state.updateTotalMb > 0
            ? `${state.updateDownloadedMb.toFixed(1)} из ${state.updateTotalMb.toFixed(1)} МБ · Не закрывайте лаунчер`
            : "Подключение к серверу обновлений…";
      }
      if (track) track.hidden = false;
      if (fill) fill.style.width = `${u.pct}%`;
      if (nowBtn) nowBtn.disabled = true;
      if (laterBtn) laterBtn.disabled = true;
    } else {
      const notes = (info?.notes || "").trim();
      if (titleEl) titleEl.textContent = `Доступно обновление v${info?.latest_version || ""}`;
      if (notesEl) {
        notesEl.textContent =
          notes || (info?.size ? `Размер: ${formatUpdateSize(info.size)} · сейчас установлена v${info?.current_version || state.currentVersion}` : "Новая версия лаунчера уже готова к установке");
      }
      if (track) track.hidden = true;
      if (fill) fill.style.width = "0%";
      if (nowBtn) {
        nowBtn.disabled = false;
        nowBtn.textContent = "Обновить сейчас";
      }
      if (laterBtn) laterBtn.disabled = false;
    }
  }

  // Settings card
  const statusEl = document.getElementById("updateStatusText");
  if (statusEl) statusEl.textContent = u.statusText;
  const tagEl = document.getElementById("updateTag");
  if (tagEl) {
    tagEl.textContent = u.tagText;
    tagEl.className = `update-tag ${u.tagClass}`;
  }
  const installBtn = document.getElementById("installUpdateBtn");
  if (installBtn) {
    const showInstall = Boolean(info && info.available) && !state.updateInstalling;
    installBtn.style.display = showInstall ? "inline-flex" : "none";
    installBtn.disabled = state.updateInstalling;
    installBtn.textContent = `⬆ Обновить до v${info?.latest_version || ""}`;
  }
  const checkBtn = document.getElementById("checkUpdatesBtn");
  if (checkBtn) {
    checkBtn.disabled = state.updateChecking || state.updateInstalling;
    checkBtn.textContent = state.updateChecking ? "Проверка…" : "🔄 Проверить обновления";
  }
}

async function initUpdater() {
  loadAutoUpdatePref();
  if (!tauriInvoke) {
    renderUpdateUI();
    return;
  }
  try {
    const ver = await tauriInvoke("get_app_version");
    state.currentVersion = ver || state.currentVersion;
  } catch (err) {
    console.error("Failed to get app version:", err);
  }
  const label = document.getElementById("appVersionLabel");
  if (label && state.currentVersion) label.textContent = `Mino v${state.currentVersion}`;
  renderUpdateUI();

  // Automatic background check shortly after start (never blocks the UI).
  if (state.autoUpdate) {
    setTimeout(() => {
      checkForUpdates(false, true);
    }, 2200);
  }
}

async function checkForUpdates(force = false, silent = false) {
  if (!tauriInvoke || state.updateChecking || state.updateInstalling) return;
  state.updateChecking = true;
  state.updateError = "";
  renderUpdateUI();
  try {
    const res = await tauriInvoke("check_for_update", { force });
    state.updateInfo = res;
    if (res && res.current_version) {
      state.currentVersion = res.current_version;
    }
    state.updateChecking = false;
    renderUpdateUI();
    if (res && res.available) {
      if (force) {
        state.updateDismissed = null;
        renderUpdateUI();
        showToast(`Доступно обновление v${res.latest_version}`);
      }
    } else if (force && !silent) {
      showToast(`У вас последняя версия Mino v${state.currentVersion}`);
    }
  } catch (err) {
    state.updateChecking = false;
    state.updateError = String(err || "неизвестная ошибка").replace(/^Error:\s*/i, "");
    renderUpdateUI();
    if (force && !silent) showToast(`Не удалось проверить обновления: ${state.updateError}`);
  }
}

async function installUpdate() {
  if (!tauriInvoke || state.updateInstalling) return;
  const info = state.updateInfo;
  if (!info || !info.available) {
    await checkForUpdates(true, false);
    return;
  }
  state.updateInstalling = true;
  state.updateRestarting = false;
  state.updateError = "";
  state.updateProgress = 0;
  state.updateDownloadedMb = 0;
  state.updateTotalMb = (info.size || 0) / 1048576;
  renderUpdateUI();
  try {
    await tauriInvoke("download_and_install_update");
    state.updateRestarting = true;
    renderUpdateUI();
  } catch (err) {
    state.updateInstalling = false;
    state.updateRestarting = false;
    state.updateProgress = 0;
    state.updateError = String(err || "неизвестная ошибка").replace(/^Error:\s*/i, "");
    renderUpdateUI();
    showToast(`Не удалось установить обновление: ${state.updateError}`);
  }
}

function wireUpdateEvents() {
  document.getElementById("checkUpdatesBtn")?.addEventListener("click", () => {
    checkForUpdates(true, false);
  });
  document.getElementById("installUpdateBtn")?.addEventListener("click", () => {
    installUpdate();
  });
  document.getElementById("updateNowBtn")?.addEventListener("click", () => {
    installUpdate();
  });
  document.getElementById("updateLaterBtn")?.addEventListener("click", () => {
    if (state.updateInfo) state.updateDismissed = state.updateInfo.latest_version;
    renderUpdateUI();
  });
  document.getElementById("autoUpdateToggle")?.addEventListener("change", (e) => {
    state.autoUpdate = Boolean(e.target.checked);
    saveAutoUpdatePref();
    if (state.autoUpdate) {
      showToast("Автопроверка обновлений включена");
      checkForUpdates(true, true);
    } else {
      showToast("Автопроверка обновлений выключена");
    }
  });
}

function wireEvents() {
  wireOnlineEvents();
  wireUpdateEvents();
  // While the game is running, keep checking its state even on other tabs so
  // the Play button unlocks as soon as Minecraft exits.
  setInterval(() => {
    if (state.activeTab !== "online" && state.gameRunning && tauriInvoke) {
      refreshOnlineStatus();
    }
  }, 4000);
  document.querySelectorAll(".nav-item").forEach((btn) => {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  });

  document.querySelectorAll("[data-goto]").forEach((btn) => {
    btn.addEventListener("click", () => switchTab(btn.dataset.goto));
  });

  document.getElementById("winMin").addEventListener("click", () => tauriWin?.minimize?.());
  document.getElementById("winMax").addEventListener("click", () => tauriWin?.toggleMaximize?.());
  document.getElementById("winClose").addEventListener("click", () => tauriWin?.close?.());

  document.getElementById("refreshBtn").addEventListener("click", () => loadRealVersions(true));
  document.getElementById("notifBtn").addEventListener("click", () => {
    document.getElementById("notifBadge").style.display = "none";
    showToast("Подключены реальные API: Mojang!");
  });
  document.getElementById("topProfileBtn").addEventListener("click", () => switchTab("profile"));
  document.getElementById("heroSettingsBtn").addEventListener("click", () => switchTab("settings"));

  document.getElementById("homeVersionSelect").addEventListener("change", (e) => {
    state.selectedVersion = e.target.value;
    invalidateModrinthCache();
    syncUserAndVersionUI();
    persistProfile();
    showToast(`Выбрана версия: ${state.selectedVersion}`);
  });

  document.getElementById("playBtn").addEventListener("click", async () => {
    if (state.gameRunning) {
      showToast("Игра уже запущена! Закрой текущее окно Minecraft.");
      return;
    }
    const playBtn = document.getElementById("playBtn");
    const btnText = document.getElementById("playBtnText");
    if (!tauriInvoke) return;

    playBtn.disabled = true;
    btnText.textContent = "Загрузка / Запуск...";
    try {
      const started = await launchGameAt(state.selectedVersion, null);
      if (!started) {
        playBtn.disabled = false;
        btnText.textContent = "Играть";
      }
    } catch (err) {
      showToast(`Ошибка запуска Minecraft: ${err}`);
      playBtn.disabled = false;
      btnText.textContent = "Играть";
    }
  });

  document.querySelectorAll(".qa-btn").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const act = btn.dataset.action;
      if (act === "folder") {
        if (tauriInvoke) {
          const path = await tauriInvoke("open_minecraft_folder");
          showToast(`Открыта папка: ${path}`);
        }
      } else if (act === "forge") {
        switchTab("versions");
        openForgeModal();
      } else if (act === "fabric") {
        switchTab("mods");
        loadModrinthCategory("mod", "fabric api");
      } else if (act === "optifine") {
        switchTab("mods");
        loadModrinthCategory("mod", "sodium");
      }
    });
  });

  document.getElementById("discordBtn").addEventListener("click", () => {
    if (tauriInvoke) tauriInvoke("open_external_url", { url: "https://discord.com" });
  });

  document.getElementById("dlPauseBtn").addEventListener("click", () => {
    if (!state.dlTimer) return;
    state.dlPaused = !state.dlPaused;
    document.getElementById("dlPauseBtn").textContent = state.dlPaused ? "▶" : "⏸";
  });

  document.getElementById("dlCancelBtn").addEventListener("click", () => {
    if (state.dlTimer) {
      clearInterval(state.dlTimer);
      state.dlTimer = null;
    }
    document.getElementById("dlProgressFill").style.width = "0%";
    document.getElementById("dlTitle").textContent = `Готов к запуску · ${state.selectedVersion}`;
    document.getElementById("dlStats").textContent = "100% · Ожидание";
    document.getElementById("playBtnText").textContent = "Играть";
    showToast("Задача отменена");
  });

  // Versions filter & search
  document.querySelectorAll("#versionFilters .pill").forEach((pill) => {
    pill.addEventListener("click", () => {
      document.querySelectorAll("#versionFilters .pill").forEach((p) => p.classList.remove("active"));
      pill.classList.add("active");
      state.versionFilter = pill.dataset.filter;
      renderVersions();
    });
  });
  document.getElementById("versionSearch").addEventListener("input", (e) => {
    state.versionSearch = e.target.value;
    renderVersions();
  });

  // Modrinth search bars
  wireSearchDebounced("modsSearch", "mod");
  wireSearchDebounced("modpacksSearch", "modpack");
  wireSearchDebounced("rpSearch", "resourcepack");
  wireSearchDebounced("shadersSearch", "shader");

  // Mod catalogue source selector (Modrinth / CurseForge / combined)
  document.querySelectorAll("#modSourcePills .pill").forEach((pill) => {
    pill.addEventListener("click", () => {
      const next = pill.dataset.source;
      if (state.modSource === next) return;
      state.modSource = next;
      document.querySelectorAll("#modSourcePills .pill").forEach((p) => p.classList.toggle("active", p === pill));
      state.modrinthCache.mod = [];
      loadModrinthCategory("mod", document.getElementById("modsSearch").value || "");
    });
  });

  // Modpacks tab source selector (Modrinth / CurseForge / combined)
  document.querySelectorAll("#modpacksSourcePills .pill").forEach((pill) => {
    pill.addEventListener("click", () => {
      const next = pill.dataset.source;
      if (state.modSource === next) return;
      state.modSource = next;
      document.querySelectorAll("#modpacksSourcePills .pill").forEach((p) => p.classList.toggle("active", p === pill));
      state.modrinthCache.modpack = [];
      loadModrinthCategory("modpack", document.getElementById("modpacksSearch").value || "");
    });
  });

  // Version filters for mod/modpack searches (фильтр версии рядом с поиском)
  document.getElementById("modVersionFilter").addEventListener("change", () => {
    state.selectedVersion = document.getElementById("modVersionFilter").value || state.selectedVersion;
    loadModrinthCategory("mod", document.getElementById("modsSearch").value || "");
  });
  document.getElementById("modpacksVersionFilter").addEventListener("change", () => {
    state.selectedVersion = document.getElementById("modpacksVersionFilter").value || state.selectedVersion;
    loadModrinthCategory("modpack", document.getElementById("modpacksSearch").value || "");
  });

  // Local file upload buttons
  document.getElementById("uploadModBtn").addEventListener("click", () => handleImportLocal("mod"));
  document.getElementById("uploadModpackBtn").addEventListener("click", () => handleImportLocal("modpack"));
  document.getElementById("uploadRpBtn").addEventListener("click", () => handleImportLocal("resourcepack"));
  document.getElementById("uploadShaderBtn").addEventListener("click", () => handleImportLocal("shader"));
  document.getElementById("uploadSkinBtn").addEventListener("click", handleSkinUpload);

  // Skin nickname search
  document.getElementById("applySkinNickBtn").addEventListener("click", applySkinByNick);
  document.getElementById("skinNickInput").addEventListener("keydown", (e) => {
    if (e.key === "Enter") applySkinByNick();
  });

  // Skin catalogue: search by name, sorting, model filter, load more
  const skinSearchInput = document.getElementById("skinCatalogSearch");
  skinSearchInput.addEventListener("input", (e) => {
    clearTimeout(state.searchTimers.skin);
    const val = e.target.value;
    state.searchTimers.skin = setTimeout(() => {
      state.skinQuery = val.trim();
      loadSkinsCatalog(true);
    }, 400);
  });
  document.getElementById("skinSortSelect").addEventListener("change", (e) => {
    state.skinSort = e.target.value || "popular";
    loadSkinsCatalog(true);
  });
  document.getElementById("skinArmsSelect").addEventListener("change", (e) => {
    state.skinArms = e.target.value;
    loadSkinsCatalog(true);
  });
  document.getElementById("skinsMoreBtn").addEventListener("click", () => {
    const btn = document.getElementById("skinsMoreBtn");
    if (btn.disabled) return;
    btn.disabled = true;
    btn.textContent = "Загрузка...";
    loadSkinsCatalog(false);
  });
  document.getElementById("skinsPresets").addEventListener("click", (e) => {
    const btn = e.target.closest("[data-apply-skin]");
    if (!btn || btn.disabled) return;
    const item = state.skinCatalog[Number(btn.dataset.applySkin)];
    if (item) applyCatalogSkin(item, btn);
  });
  document.getElementById("skinsCreditLink").addEventListener("click", (e) => {
    e.preventDefault();
    if (tauriInvoke) tauriInvoke("open_external_url", { url: "https://mosaicary.com/skins" });
  });

  // Profile modal
  const modal = document.getElementById("profileModal");
  document.getElementById("editProfileBtn").addEventListener("click", () => modal.classList.add("open"));
  document.getElementById("closeModalBtn").addEventListener("click", () => modal.classList.remove("open"));
  document.getElementById("cancelModalBtn").addEventListener("click", () => modal.classList.remove("open"));
  document.getElementById("saveModalBtn").addEventListener("click", () => {
    const newName = document.getElementById("modalNameInput").value.trim();
    if (newName && newName !== state.username) {
      state.username = newName;
      state.customUuid = null;
    }
    state.selectedVersion = document.getElementById("modalVersionSelect").value;
    syncUserAndVersionUI();
    persistProfile();
    modal.classList.remove("open");
    showToast("Профиль сохранён на ПК!");
  });

  document.getElementById("importLegacyBtn").addEventListener("click", importFromLegacyLauncher);
  document.getElementById("importLegacyModalBtn").addEventListener("click", async () => {
    await importFromLegacyLauncher();
    modal.classList.remove("open");
  });

  document.getElementById("saveProfileTabBtn").addEventListener("click", () => {
    const newName = document.getElementById("profileNameInput").value.trim();
    if (newName && newName !== state.username) {
      state.username = newName;
      state.customUuid = null;
    }
    state.accountType = document.getElementById("accountTypeSelect").value;
    syncUserAndVersionUI();
    persistProfile();
    showToast("Профиль сохранён на ПК!");
  });

  document.getElementById("ramSlider").addEventListener("input", (e) => {
    state.ramMb = Number(e.target.value);
    document.getElementById("ramValueLabel").textContent = `${state.ramMb} МБ`;
  });

  document.getElementById("saveSettingsBtn").addEventListener("click", () => {
    state.fullscreen = document.getElementById("fullscreenToggle").checked;
    state.closeOnLaunch = document.getElementById("closeOnLaunchToggle").checked;
    state.jvmArgs = document.getElementById("jvmArgsInput").value;
    persistProfile();
    showToast("Настройки сохранены на ПК!");
  });

  document.getElementById("replayTourBtn").addEventListener("click", () => startTour());

  document.getElementById("createProfileBtn").addEventListener("click", () => {
    const name = document.getElementById("welcomeNameInput").value.trim() || "Hevik";
    state.username = name;
    state.skinName = name;
    state.selectedVersion = document.getElementById("welcomeVersionSelect").value;
    state.accountType = document.getElementById("welcomeAccountSelect").value;
    document.getElementById("welcomeModal").classList.remove("open");
    syncUserAndVersionUI();
    persistProfile();
    showToast(`Профиль ${state.username} создан и сохранён!`);
    startTour();
  });

  document.getElementById("tourNextBtn").addEventListener("click", () => {
    if (state.tourStep < TOUR_STEPS.length - 1) {
      state.tourStep += 1;
      showTourStep();
    } else {
      finishTour();
    }
  });
  document.getElementById("tourSkipBtn").addEventListener("click", () => finishTour());

  document.getElementById("closeDepsModalBtn").addEventListener("click", () => {
    document.getElementById("depsModal").classList.remove("open");
  });

  document.getElementById("installForgeBtn")?.addEventListener("click", () => {
    openForgeModal();
  });
  document.getElementById("closeForgeModalBtn")?.addEventListener("click", () => {
    document.getElementById("forgeModal").classList.remove("open");
  });
  document.getElementById("forgeCancelBtn")?.addEventListener("click", () => {
    document.getElementById("forgeModal").classList.remove("open");
  });
  document.getElementById("forgeInstallBtn")?.addEventListener("click", () => {
    installForgeFromModal();
  });

  // Listen to real Rust download progress & game status events
  if (tauriListen) {
    tauriListen("download-progress", (event) => {
      const p = event.payload;
      document.getElementById("dlTitle").textContent = p.label;
      document.getElementById("dlProgressFill").style.width = `${p.percent}%`;
      if (p.done) {
        document.getElementById("dlStats").textContent = `100% · ${p.total_mb.toFixed(1)} МБ`;
      } else {
        const tot = p.total_mb > 0 ? ` / ${p.total_mb.toFixed(1)} МБ` : "";
        document.getElementById("dlStats").textContent = `${p.downloaded_mb.toFixed(1)} МБ${tot} · ${p.percent}%`;
      }
    });

    tauriListen("game-status", (event) => {
      const s = event.payload;
      updateGameRunningUI(Boolean(s.running), s.version);
      if (!s.running && s.crash_reason) {
        showToast(`Minecraft завершился с ошибкой: ${s.crash_reason}`);
      }
    });

    tauriListen("update-progress", (event) => {
      const p = event.payload || {};
      state.updateProgress = p.percent || 0;
      state.updateDownloadedMb = p.downloaded_mb || 0;
      state.updateTotalMb = p.total_mb || 0;
      if (state.updateInstalling) renderUpdateUI();
    });
  }
}

window.addEventListener("DOMContentLoaded", async () => {
  wireEvents();
  const exists = await loadSavedProfile();
  await loadSkinState();
  populateVersionSelects();
  syncUserAndVersionUI();
  initUpdater();

  // Fetch real Mojang versions & Modrinth popular items in background
  loadRealVersions(false);
  loadHomePopularFromModrinth();

  setTimeout(() => {
    document.getElementById("splashScreen").classList.add("hide");
    if (!exists) {
      document.getElementById("welcomeModal").classList.add("open");
    } else if (!state.onboardingDone) {
      startTour();
    }
  }, 900);
});
