const loadingEl = document.getElementById("loading");
const gateEl = document.getElementById("gate");
const gateSecret = document.getElementById("gate-secret");
const gateError = document.getElementById("gate-error");
const gateSubmit = document.getElementById("gate-submit");
const GATE_KEY = "openatrading-gate-unlocked";
const API_BASE = (window.__OPENATRADING_API_BASE__ || "").replace(/\/$/, "");
const BUILD_ID = new URL(import.meta.url).searchParams.get("v") || Date.now().toString(36);

function showError(message) {
  if (!loadingEl) return;
  loadingEl.classList.remove("hidden");
  loadingEl.innerHTML = `<div class="error">${message}</div>`;
}

function keepKeyboardClosed(node) {
  if (node.tagName !== "INPUT") return;
  const touchOnly = window.matchMedia?.("(hover: none) and (pointer: coarse)").matches ?? false;
  if (touchOnly) {
    node.readOnly = true;
    node.setAttribute("inputmode", "none");
  }
}

function watchPlatformInput() {
  document.querySelectorAll("body > input").forEach(keepKeyboardClosed);
  new MutationObserver((records) => {
    for (const record of records) {
      record.addedNodes.forEach(keepKeyboardClosed);
    }
  }).observe(document.body, { childList: true });
}

function correctDevicePixelContentBoxSize() {
  const proto = window.ResizeObserverEntry?.prototype;
  const descriptor = proto && Object.getOwnPropertyDescriptor(proto, "devicePixelContentBoxSize");
  if (!descriptor?.get) return;
  Object.defineProperty(proto, "devicePixelContentBoxSize", {
    ...descriptor,
    get() {
      const sizes = descriptor.get.call(this);
      const device = sizes?.[0];
      const { width, height } = this.contentRect;
      const dpr = window.devicePixelRatio || 1;
      const expectedWidth = width * dpr;
      const expectedHeight = height * dpr;
      if (
        device &&
        Math.abs(device.inlineSize - expectedWidth) <= 1 &&
        Math.abs(device.blockSize - expectedHeight) <= 1
      ) {
        return sizes;
      }
      return [{ inlineSize: Math.round(expectedWidth), blockSize: Math.round(expectedHeight) }];
    },
  });
}

async function fetchJson(url, init) {
  const resp = await fetch(url, init);
  const text = await resp.text();
  if (!resp.ok) {
    if (resp.status === 401) throw new Error("密码错误");
    const hint =
      !API_BASE && resp.status === 404
        ? "（请检查 OPENATRADING_API_BASE_URL 是否已在 Vercel 环境变量中配置并重新部署）"
        : "";
    throw new Error(`请求失败 (HTTP ${resp.status}): ${url}${hint}`);
  }
  try {
    return JSON.parse(text);
  } catch {
    throw new Error(`接口返回不是有效 JSON: ${url}`);
  }
}

async function unlockGate() {
  const gateResp = await fetchJson(`${API_BASE}/api/app/gate`);
  if (!gateResp.required) return true;
  if (sessionStorage.getItem(GATE_KEY) === "1") return true;

  const urlSecret = new URLSearchParams(window.location.search).get("secret");
  const tryUnlock = async (secret) => {
    await fetchJson(`${API_BASE}/api/app/unlock`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ secret }),
    });
  };
  if (urlSecret) {
    try {
      await tryUnlock(urlSecret);
      sessionStorage.setItem(GATE_KEY, "1");
      return true;
    } catch {
      /* fall through to prompt */
    }
  }

  gateEl.classList.remove("hidden");
  return new Promise((resolve) => {
    const submit = async () => {
      const secret = gateSecret.value;
      if (!secret) return;
      gateSubmit.disabled = true;
      gateError.textContent = "";
      try {
        await tryUnlock(secret);
        sessionStorage.setItem(GATE_KEY, "1");
        gateEl.classList.add("hidden");
        resolve(true);
      } catch (error) {
        gateError.textContent = error.message || "密码错误";
      } finally {
        gateSubmit.disabled = false;
      }
    };
    gateSubmit.addEventListener("click", submit);
    gateSecret.addEventListener("keydown", (event) => {
      if (event.key === "Enter") submit();
    });
    gateSecret.focus();
  });
}

async function init() {
  watchPlatformInput();
  correctDevicePixelContentBoxSize();
  try {
    const allowed = await unlockGate();
    if (!allowed) return;
    const assetQuery = `?v=${encodeURIComponent(BUILD_ID)}`;
    const wasm = await import(`/app/wasm/openatrading_desktop.js${assetQuery}`);
    await wasm.default(`/app/wasm/openatrading_desktop_bg.wasm${assetQuery}`);
    await wasm.run(API_BASE || undefined);
    loadingEl?.classList.add("hidden");
  } catch (error) {
    console.error("Failed to initialize OpenATrading:", error);
    showError(`启动失败：${escapeHtml(String(error))}`);
  }
}

function escapeHtml(value) {
  return value.replace(/[&<>"']/g, (ch) => ({
    "&": "&amp;",
    "<": "&lt;",
    ">": "&gt;",
    '"': "&quot;",
    "'": "&#39;",
  })[ch]);
}

init();
