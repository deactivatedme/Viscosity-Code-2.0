import { PanelTabs } from "../lsp/components";
import { useText } from "../voice/strings";
import { ChevronDown, Columns2, Plus, Trash2, X } from "lucide-react";
import { useEffect, useRef } from "react";
import type { PointerEvent } from "react";
import { IconButton, TextInput } from "../../design/primitives/controls";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import type { TerminalTab as Tab } from "./layout";
import type { TerminalSession } from "./TerminalSession";
import { TerminalPane } from "./TerminalPane";
import { terminalStore } from "./terminalStore";
import {
  TerminalShareBadge,
  terminalTabMenu,
} from "../codeshare/SharedTerminals";
import { codeshareStore } from "../codeshare/store";
import styles from "./terminal.module.css";

function TerminalTab({
  tab,
  session,
  active,
}: {
  tab: Tab;
  session: TerminalSession;
  active: boolean;
}) {
  const info = terminalStore((state) => state.sessions.get(tab.activePaneId));
  const editing = terminalStore((state) => state.renameId === tab.id);
  const guest = codeshareStore((state) => state.role === "guest");
  const field = useRef<HTMLInputElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const select = `terminal.tab.select:${tab.id}`;
  const close = `terminal.tab.close:${tab.id}`;
  const rename = `terminal.tab.rename:${tab.id}`;
  const apply = `terminal.tab.applyRename:${tab.id}`;
  const cancel = `terminal.tab.cancelRename:${tab.id}`;
  useEffect(() => {
    const commands = [
      registerCommand({
        id: select,
        title: "Select Terminal",
        category: "Terminal",
        hidden: true,
        run: () => session.activate(tab.id),
      }),
      registerCommand({
        id: close,
        title: "Close Terminal",
        category: "Terminal",
        hidden: true,
        run: () => session.closeTab(tab.id).catch(showError),
      }),
      registerCommand({
        id: rename,
        title: "Rename Terminal",
        category: "Terminal",
        hidden: true,
        run: () => session.startRename(tab.id),
      }),
      registerCommand({
        id: apply,
        title: "Apply Terminal Name",
        category: "Terminal",
        hidden: true,
        run: () => session.rename(tab.id, field.current?.value),
      }),
      registerCommand({
        id: cancel,
        title: "Cancel Terminal Rename",
        category: "Terminal",
        hidden: true,
        run: () => session.rename(tab.id),
      }),
    ];
    return () => commands.forEach((dispose) => dispose());
  }, [session, tab.id, select, close, rename, apply, cancel]);
  useEffect(() => {
    if (editing) {
      field.current?.focus();
      field.current?.select();
    } else if (active)
      button.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [editing, active]);

  return (
    <div
      className={styles.tab}
      data-active={active}
      onAuxClick={(event) => {
        if (event.button === 1) {
          event.preventDefault();
          void runCommand(close);
        }
      }}
    >
      {editing ? (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            void runCommand(apply);
          }}
        >
          <TextInput
            ref={field}
            defaultValue={tab.name}
            aria-label="Terminal name"
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                void runCommand(cancel);
              }
            }}
          />
        </form>
      ) : (
        <button
          type="button"
          ref={button}
          role="tab"
          aria-selected={active}
          tabIndex={active ? 0 : -1}
          title={tab.name}
          className={styles.tabLabel}
          onClick={() => void runCommand(select)}
          onDoubleClick={() => void runCommand(rename)}
          onContextMenu={(event) => {
            if (
              terminalTabMenu(tab.activePaneId, {
                x: event.clientX,
                y: event.clientY,
              })
            )
              event.preventDefault();
          }}
        >
          <span>{tab.name}</span>
          <TerminalShareBadge ptyId={tab.activePaneId} />
          {info?.exited && info.exitCode !== null && (
            <span
              className={
                info.exitCode === 0 ? styles.exitZero : styles.exitError
              }
            >
              {" "}
              · {info.exitCode}
            </span>
          )}
        </button>
      )}
      {!guest && (
        <IconButton
          label={`Close ${tab.name}`}
          size="sm"
          className={styles.tabClose}
          onClick={() => void runCommand(close)}
        >
          <X size={12} />
        </IconButton>
      )}
    </div>
  );
}

function PaneGrid({
  tab,
  visible,
  session,
}: {
  tab: Tab;
  visible: boolean;
  session: TerminalSession;
}) {
  const drag = useRef<{
    index: number;
    x: number;
    sizes: number[];
    left: number;
    right: number;
  } | null>(null);
  const begin = (event: PointerEvent<HTMLDivElement>, index: number) => {
    if (event.button !== 0) return;
    const left =
      event.currentTarget.previousElementSibling?.getBoundingClientRect().width;
    const right =
      event.currentTarget.nextElementSibling?.getBoundingClientRect().width;
    if (!left || !right) return;
    drag.current = { index, x: event.clientX, sizes: tab.sizes, left, right };
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const move = (event: PointerEvent<HTMLDivElement>) => {
    const current = drag.current;
    if (!current) return;
    const { index, x, left, right } = current;
    const sizes = [...current.sizes];
    const total = sizes[index] + sizes[index + 1];
    const delta = Math.max(
      120 - left,
      Math.min(right - 120, event.clientX - x),
    );
    sizes[index] = ((left + delta) / (left + right)) * total;
    sizes[index + 1] = total - sizes[index];
    session.resizeSplit(tab.id, sizes);
  };
  return (
    <div
      role="tabpanel"
      aria-label={tab.name}
      hidden={!visible}
      className={styles.panes}
      style={{
        gridTemplateColumns: tab.sizes
          .map((size) => `minmax(120px, ${size}fr)`)
          .join(" var(--vc-space-2) "),
      }}
    >
      {tab.panes.flatMap((id, index) => [
        <TerminalPane
          key={id}
          id={id}
          session={session}
          tab={tab.id}
          index={index}
          active={visible && tab.activePaneId === id}
        />,
        ...(index < tab.panes.length - 1
          ? [
              <div
                key={`split:${id}`}
                className={styles.paneSplitter}
                role="separator"
                aria-label={`Resize terminal panes ${index + 1} and ${index + 2}`}
                aria-orientation="vertical"
                onPointerDown={(event) => begin(event, index)}
                onPointerMove={move}
                onLostPointerCapture={() => {
                  drag.current = null;
                }}
              />,
            ]
          : []),
      ])}
    </div>
  );
}

export default function TerminalPanel({
  session,
  otherPanel = false,
  extraTabs = false,
}: {
  session: TerminalSession;
  otherPanel?: boolean;
  extraTabs?: boolean;
}) {
  const heading = useText("terminal.header");
  const layout = terminalStore((state) => state.layout);
  const guestPanel = codeshareStore((state) => state.role === "guest");
  const visible = terminalStore((state) => state.visible);
  const height = terminalStore((state) => state.height);
  const drag = useRef<{ y: number; height: number; max: number } | null>(null);
  const begin = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    const panel = event.currentTarget.parentElement;
    const main = panel?.parentElement;
    if (!panel || !main) return;
    drag.current = {
      y: event.clientY,
      height: panel.getBoundingClientRect().height,
      max: Math.max(120, Math.floor(main.getBoundingClientRect().height * 0.8)),
    };
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const move = (event: PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    const { y, height, max } = drag.current;
    session.resizePanel(
      Math.round(Math.max(120, Math.min(max, height + y - event.clientY))),
    );
  };
  const actions = [
    ["terminal.new", "New Terminal", Plus],
    ["terminal.newWithShell", "Choose Shell", ChevronDown],
    ["terminal.split", "Split Terminal", Columns2],
    ["terminal.kill", "Kill Terminal", Trash2],
    ["terminal.hidePanel", "Close Panel", X],
  ] as const;

  return (
    <section
      aria-label="Terminal panel"
      className={styles.panel}
      hidden={!visible || otherPanel}
      style={{ height }}
    >
      <div
        className={styles.heightSplitter}
        role="separator"
        aria-orientation="horizontal"
        aria-label="Resize terminal panel"
        onPointerDown={begin}
        onPointerMove={move}
        onLostPointerCapture={() => {
          drag.current = null;
        }}
      />
      <div className={styles.header}>
        <h2>{heading}</h2>
        {extraTabs && !otherPanel && <PanelTabs terminal={session} />}
        <div role="tablist" aria-label="Terminals" className={styles.tabs}>
          {layout.tabs.map((tab) => (
            <TerminalTab
              key={tab.id}
              tab={tab}
              session={session}
              active={tab.id === layout.activeTabId}
            />
          ))}
        </div>
        <div className={styles.actions}>
          {!guestPanel &&
            actions.map(([id, label, Icon]) => (
              <IconButton
                key={id}
                label={label}
                size="sm"
                disabled={
                  (id === "terminal.split" || id === "terminal.kill") &&
                  !layout.tabs.length
                }
                onClick={() => void runCommand(id)}
              >
                <Icon size={14} />
              </IconButton>
            ))}
        </div>
      </div>
      {layout.tabs.map((tab) => (
        <PaneGrid
          key={tab.id}
          tab={tab}
          visible={tab.id === layout.activeTabId}
          session={session}
        />
      ))}
    </section>
  );
}
