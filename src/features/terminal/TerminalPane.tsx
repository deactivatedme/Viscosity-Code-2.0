import { useEffect, useRef } from "react";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import type { ITerminalOptions, ITheme } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { rgba } from "../background/colors";
import {
  getSurfaceOpacity,
  getTheme,
  subscribeTheme,
} from "../../design/theme";
import { setContext } from "../../shell/contexts";
import { terminalHandlesKey } from "../../shell/keybindings";
import { showError } from "../../shell/toasts";
import { getSetting, settingsStore } from "../settings/settingsStore";
import type { TerminalSession } from "./TerminalSession";
import styles from "./terminal.module.css";

function theme(): ITheme | undefined {
  const palette = getTheme()?.terminal;
  if (!palette) return;
  const { selection, ...colors } = palette;
  const opacity = getSurfaceOpacity();
  return {
    ...colors,
    selectionBackground: selection,
    background:
      opacity === undefined
        ? colors.background
        : rgba(colors.background, opacity),
  };
}

function options(): ITerminalOptions {
  return {
    fontFamily:
      getSetting("terminal.fontFamily") ||
      getComputedStyle(document.documentElement)
        .getPropertyValue("--vc-font-mono")
        .trim(),
    fontSize: getSetting("terminal.fontSize"),
    lineHeight: getSetting("terminal.lineHeight"),
    cursorBlink: getSetting("terminal.cursorBlink"),
    cursorStyle: getSetting("terminal.cursorStyle"),
    scrollback: getSetting("terminal.scrollback"),
  };
}

export function TerminalPane({
  session,
  id,
  tab,
  active,
  index,
}: {
  session: Pick<
    TerminalSession,
    "activate" | "bind" | "resize" | "write" | "title"
  >;
  id: string;
  tab: string;
  active: boolean;
  index: number;
}) {
  const container = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const node = container.current;
    if (!node) return;
    const term = new Terminal({
      ...options(),
      allowProposedApi: false,
      allowTransparency: getSurfaceOpacity() !== undefined,
      theme: theme(),
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(node);
    term.attachCustomKeyEventHandler((event) => terminalHandlesKey(event));
    const copy = async () => {
      const text = term.getSelection();
      if (!text) return;
      if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
      await navigator.clipboard.writeText(text);
    };
    const paste = async () => {
      if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
      const text = await navigator.clipboard.readText();
      if (text) term.paste(text);
    };
    const unbind = session.bind(id, {
      focus: () => term.focus(),
      write: (data) => term.write(data),
      input: (data) => term.input(data, true),
      bufferSummary: () => ({
        rows: term.rows,
        cols: term.cols,
        firstLines: Array.from(
          { length: Math.min(3, term.rows) },
          (_, index) =>
            term.buffer.active
              .getLine(term.buffer.active.viewportY + index)
              ?.translateToString(true) ?? "",
        ),
      }),
      clear: () => term.clear(),
      copy,
      paste,
    });

    let timer: ReturnType<typeof setTimeout> | undefined;
    const resize = () => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (node.clientHeight < 2 || node.clientWidth < 2) return;
        fit.fit();
        void session.resize(
          id,
          Math.max(2, Math.min(1000, term.cols)),
          Math.max(2, Math.min(1000, term.rows)),
        );
      }, 50);
    };
    const observer = new ResizeObserver(resize);
    observer.observe(node);
    resize();

    const focus = () => {
      setContext("terminalFocus", true);
      session.activate(tab, id, false);
    };
    const blur = () => setContext("terminalFocus", false);
    const input = term.textarea;
    input?.setAttribute("aria-label", "Terminal input");
    input?.addEventListener("focus", focus);
    input?.addEventListener("blur", blur);
    const listeners = [
      term.onData((data) => session.write(id, data)),
      term.onTitleChange((title) => session.title(id, title)),
      term.onSelectionChange(() => {
        if (getSetting("terminal.copyOnSelect")) void copy().catch(showError);
      }),
    ];
    const untheme = subscribeTheme(() => {
      term.options.allowTransparency = getSurfaceOpacity() !== undefined;
      term.options.theme = theme();
    });
    const unsettings = settingsStore.subscribe(() => {
      term.options = options();
      resize();
    });
    return () => {
      clearTimeout(timer);
      observer.disconnect();
      if (document.activeElement === input) blur();
      input?.removeEventListener("focus", focus);
      input?.removeEventListener("blur", blur);
      listeners.forEach((listener) => listener.dispose());
      untheme();
      unsettings();
      unbind();
      term.dispose();
    };
  }, [session, id, tab]);

  return (
    <div
      role="region"
      aria-label={`Terminal pane ${index + 1}`}
      className={styles.pane}
      data-active={active}
    >
      <div className={styles.viewport} ref={container} />
    </div>
  );
}
