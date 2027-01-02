// Independent of the module graph: even a broken import must leave a way to repair the page.
(() => {
  const page = location.pathname;
  const version = new URL(document.currentScript.src).searchParams.get("v");
  const $ = (id) => document.getElementById(id);
  const app = $("application");
  const repair = $("repair");
  const help = $("install-help");
  const install = $("install");
  const standalone = navigator.standalone || matchMedia("(display-mode: standalone)").matches;
  const worker = navigator.serviceWorker;
  if (!worker || !isSecureContext) return;

  let language;
  try { language = localStorage.getItem("watra-language"); } catch {}
  const pl = (new URL(location.href).searchParams.get("lang") || language || navigator.language).startsWith("pl");
  const show = (polish, english) => {
    app.open = true;
    $("diagnosis").textContent = pl ? polish : english;
  };
  app.hidden = false;
  if (!standalone) {
    help.textContent = pl ? "W menu przeglądarki wybierz „Dodaj do ekranu początkowego”. Na iPhonie otwórz najpierw Udostępnij."
      : "Choose Add to Home Screen in the browser menu. On iPhone, open Share first.";
    addEventListener("beforeinstallprompt", (event) => {
      event.preventDefault();
      install.hidden = false;
      help.hidden = true;
      install.onclick = async () => {
        install.hidden = true;
        await event.prompt();
        help.hidden = false;
      };
    });
    addEventListener("appinstalled", () => { install.hidden = help.hidden = true; });
  }

  // Never interrupt a press, a form or a firmware transfer. The next launch uses the new copy.
  let changes = 0;
  for (const event of ["pointerdown", "keydown", "input"]) {
    addEventListener(event, () => changes++, { capture: true });
  }
  let running = false;
  let damaged = false;
  let busy = 0;
  addEventListener("watra-busy", (event) => {
    busy += event.detail;
    repair.disabled = running || busy > 0;
  });
  const guard = "watra-reload-" + page;
  async function check(manual = false) {
    if (running || !navigator.onLine) {
      if (manual) show("Brak sieci. Spróbuj po połączeniu.", "Offline. Try again when connected.");
      return;
    }
    const before = manual ? changes : 0;
    running = true;
    repair.disabled = true;
    const force = manual || damaged;
    if (force) show("Pobieram nową kopię…", "Downloading a fresh copy…");
    try {
      await worker.register("/offline.js", { updateViaCache: "none" });
      const { active } = await worker.ready;
      const next = await new Promise((resolve) => {
        const channel = new MessageChannel();
        const timer = setTimeout(() => resolve(null), 60000);
        channel.port1.onmessage = (e) => {
          clearTimeout(timer);
          resolve(e.data);
        };
        active.postMessage({ page, force }, [channel.port2]);
      });
      if (!next) throw Error();
      if (!force && damaged) return;
      if (!force && next === version) return;
      let recent = false;
      if (!manual) {
        recent = true;
        try {
          recent = Date.now() - Number(sessionStorage.getItem(guard)) < 60000;
          sessionStorage.setItem(guard, String(Date.now()));
        } catch {}
      }
      if (recent || busy || changes !== before) {
        show("Nowa kopia jest gotowa. Otwórz aplikację ponownie.", "Fresh copy ready. Reopen the app.");
        return;
      }
      location.reload();
    } catch {
      if (force) show("Nie udało się pobrać panelu. Sprawdź połączenie i spróbuj ponownie.",
        "Could not download the panel. Check your connection and try again.");
    } finally {
      running = false;
      repair.disabled = busy > 0;
      if (!force && damaged) check();
    }
  }
  function broken() {
    if (damaged) return;
    damaged = true;
    show("Nie udało się uruchomić panelu.", "The panel could not start.");
    check();
  }
  repair.onclick = () => check(true);
  addEventListener("watra-damaged", broken);
  addEventListener("watra-update", () => check());
  addEventListener("online", () => check());
  document.addEventListener("visibilitychange", () => { if (!document.hidden) check(); });
  addEventListener("load", () => { if (!app.dataset.started) broken(); });
  check();
})();
