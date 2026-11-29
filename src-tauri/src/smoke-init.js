(() => {
  const messages = [];
  const errors = [];
  const cancellations = [];
  const violations = [];
  const workers = [];
  const add = (list, entry) => {
    if (list.length < 500) list.push(entry);
  };
  for (const level of ["error", "warn"]) {
    const original = console[level];
    console[level] = (...args) => {
      add(messages, { level, message: args.map(String).join(" ") });
      original.apply(console, args);
    };
  }
  window.addEventListener(
    "error",
    (event) => {
      const resource = event.target?.src ?? event.target?.href;
      add(errors, resource ? { resource } : { message: event.message });
    },
    true,
  );
  window.addEventListener("unhandledrejection", (event) => {
    const reason = event.reason;
    // Monaco uses this typed rejection for canceled operations. Keep it in the
    // evidence separately from uncaught exceptions and unexpected rejections.
    if (
      reason instanceof Error &&
      reason.name === "Canceled" &&
      reason.message === "Canceled"
    )
      add(cancellations, { message: String(reason) });
    else add(errors, { message: String(reason) });
  });
  window.addEventListener("securitypolicyviolation", (event) => {
    add(violations, {
      blocked: event.blockedURI,
      directive: event.effectiveDirective,
    });
  });
  window.Worker = new Proxy(window.Worker, {
    construct(target, args) {
      const worker = Reflect.construct(target, args);
      const entry = { url: String(args[0]), ready: false, error: null };
      add(workers, entry);
      worker.addEventListener(
        "message",
        () => {
          entry.ready = true;
        },
        { once: true },
      );
      worker.addEventListener("error", (event) => {
        entry.error = event.message;
      });
      return worker;
    },
  });

  window.__vcSmoke = () => {
    const font = (selector) => {
      const node = document.querySelector(selector);
      return node ? getComputedStyle(node).fontFamily : null;
    };
    const root = document.documentElement;
    const styles = getComputedStyle(root);
    const editor = document.querySelector(".monaco-editor .view-lines");
    const row = document.querySelector(".xterm-rows > div");
    return {
      userAgent: navigator.userAgent,
      devicePixelRatio,
      editorFontPx: editor
        ? parseFloat(getComputedStyle(editor).fontSize)
        : null,
      terminalRowHeight: row ? row.getBoundingClientRect().height : null,
      innerSize: [innerWidth, innerHeight],
      fonts: {
        status: document.fonts.status,
        families: Object.fromEntries(
          [
            "Inter Variable",
            "Source Serif 4 Variable",
            "JetBrains Mono Variable",
          ].map((family) => [family, document.fonts.check(`16px "${family}"`)]),
        ),
        loaded: [...document.fonts]
          .filter((face) => face.status === "loaded")
          .map((face) => face.family),
        body: font("body"),
        greeting: font("h1"),
        editor: font(".monaco-editor .view-lines"),
      },
      background: styles.getPropertyValue("--vc-bg-0").trim(),
      accent: styles.getPropertyValue("--vc-accent").trim(),
      themeType: root.dataset.themeType,
      window: {
        titleBar: !!document.querySelector("[data-titlebar]"),
        maximized: root.dataset.windowMaximized ?? null,
        frame: root.dataset.windowFrame ?? null,
        controls: [
          ...document.querySelectorAll('[data-titlebar] [role="group"] button'),
        ].map((button) => button.getAttribute("aria-label")),
      },
      layout: document.querySelector('nav[aria-label="Views"]')
        ? "chat"
        : document.querySelector('nav[aria-label="Activity"]')
          ? "ide"
          : null,
      messages,
      errors,
      cancellations,
      violations,
      workers,
      zeroTransferResources: performance
        .getEntriesByType("resource")
        .filter((resource) => resource.transferSize === 0)
        .map((resource) => ({
          name: resource.name,
          status: resource.responseStatus ?? null,
        })),
    };
  };
  const persist = () => {
    window.__TAURI_INTERNALS__
      ?.invoke("rpc", {
        method: "host.smokeDiagnostics",
        params: window.__vcSmoke(),
      })
      .catch(console.error);
  };
  if (window.__vcSmokeStreaming)
    window.addEventListener(
      "load",
      () => {
        persist();
        setInterval(persist, 1000);
      },
      { once: true },
    );
})();
