import { useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { PanelLeft, Search } from "lucide-react";
import { AppMark } from "../design/AppMark";
import { runCommand } from "./commands";
import { useShortcut } from "./keybindings";
import { showError } from "./toasts";
import { detectPlatform, titleBarState } from "./titleBarModel";
import styles from "./titleBar.module.css";
import { CodeshareStatus } from "../features/codeshare/TitleStatus";

const platform = detectPlatform();

/** Tracks the native maximized state through resize events. */
function useMaximized(desktop: boolean) {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (!desktop) return;
    const window = getCurrentWindow();
    let alive = true;
    const read = () =>
      window
        .isMaximized()
        .then((value) => {
          if (alive) setMaximized(value);
        })
        .catch(console.warn);
    void read();
    const stop = window.onResized(() => void read());
    return () => {
      alive = false;
      void stop.then((unlisten) => unlisten()).catch(console.warn);
    };
  }, [desktop]);
  return maximized;
}

function windowAction(action: "minimize" | "toggleMaximize" | "close") {
  const window = getCurrentWindow();
  void window[action]().catch(showError);
}

/** Crisp 10px line glyphs (Segoe Fluent geometry), not font icons. */
function Glyph({
  kind,
}: {
  kind: "minimize" | "maximize" | "restore" | "close";
}) {
  return (
    <svg
      width="10"
      height="10"
      viewBox="0 0 10 10"
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeWidth="1"
      shapeRendering={kind === "close" ? "geometricPrecision" : "crispEdges"}
    >
      {kind === "minimize" && <path d="M0 5.5H10" />}
      {kind === "maximize" && <rect x="0.5" y="0.5" width="9" height="9" />}
      {kind === "restore" && (
        <>
          <rect x="0.5" y="2.5" width="7" height="7" />
          <path d="M2.5 2.5V0.5H9.5V7.5H7.5" />
        </>
      )}
      {kind === "close" && <path d="M0.5 0.5L9.5 9.5M9.5 0.5L0.5 9.5" />}
    </svg>
  );
}

/** Codeshare status: participants, the share control, or the guest indicator. */
export function TitleBarStatus() {
  return <CodeshareStatus />;
}

export function TitleBar({
  sidebarCollapsed,
  sidebarAvailable,
}: {
  sidebarCollapsed: boolean;
  sidebarAvailable: boolean;
}) {
  const desktop = isTauri();
  const maximized = useMaximized(desktop);
  const state = titleBarState({
    platform,
    desktop,
    maximized,
    sidebarCollapsed,
    sidebarAvailable,
  });
  const keys = useShortcut("palette.search");
  const toggleKeys = useShortcut("view.toggleSidebar");
  const drag = state.dragRegion ? { "data-tauri-drag-region": "deep" } : {};
  useEffect(() => {
    const root = document.documentElement;
    root.dataset.windowFrame = String(state.frame);
    root.dataset.windowMaximized = String(maximized);
    return () => {
      delete root.dataset.windowFrame;
      delete root.dataset.windowMaximized;
    };
  }, [state.frame, maximized]);
  const brand = (
    <span className={styles.brand}>
      <AppMark size={18} />
      <span>Viscosity Code</span>
    </span>
  );
  return (
    <header
      className={styles.bar}
      aria-label="Title bar"
      data-titlebar=""
      data-platform={platform}
      data-desktop={desktop}
      data-collapsed={sidebarCollapsed || !sidebarAvailable}
      onContextMenu={(event) => {
        if (event.target === event.currentTarget) event.preventDefault();
      }}
      {...drag}
    >
      <div className={styles.segment}>
        {state.macInset && <span className={styles.macInset} />}
        {state.sidebarToggle && (
          <button
            type="button"
            className={styles.toggle}
            aria-label={
              sidebarCollapsed ? "Expand sidebar" : "Collapse sidebar"
            }
            aria-pressed={!sidebarCollapsed}
            data-tooltip={
              sidebarCollapsed ? "Expand sidebar" : "Collapse sidebar"
            }
            data-tooltip-keys={toggleKeys ?? undefined}
            onClick={() => void runCommand("view.toggleSidebar")}
          >
            <PanelLeft size={16} aria-hidden="true" />
          </button>
        )}
        {!state.brandInBar && brand}
      </div>
      <div className={styles.center}>
        <div className={styles.lead}>{state.brandInBar && brand}</div>
        <button
          type="button"
          className={styles.search}
          aria-label="Search or run a command"
          onClick={() => void runCommand("palette.search")}
        >
          <Search size={14} aria-hidden="true" />
          <span className={styles.searchText}>Search or run a command</span>
          {keys && <kbd>{keys}</kbd>}
        </button>
        <div />
      </div>
      <div className={styles.end}>
        <TitleBarStatus />
        {state.windowControls && (
          <div className={styles.controls} role="group" aria-label="Window">
            <button
              type="button"
              tabIndex={-1}
              className={styles.control}
              aria-label="Minimize"
              onClick={() => windowAction("minimize")}
            >
              <Glyph kind="minimize" />
            </button>
            <button
              type="button"
              tabIndex={-1}
              className={styles.control}
              aria-label={
                state.maximizeAction === "restore" ? "Restore" : "Maximize"
              }
              data-window-maximized={maximized}
              onClick={() => windowAction("toggleMaximize")}
            >
              <Glyph kind={state.maximizeAction} />
            </button>
            <button
              type="button"
              tabIndex={-1}
              className={`${styles.control} ${styles.close}`}
              aria-label="Close"
              onClick={() => windowAction("close")}
            >
              <Glyph kind="close" />
            </button>
          </div>
        )}
      </div>
    </header>
  );
}
