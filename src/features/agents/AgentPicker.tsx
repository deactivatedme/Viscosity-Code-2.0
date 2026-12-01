import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import {
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  Search,
  TriangleAlert,
} from "lucide-react";
import {
  Popover,
  returnFocusFrom,
  ScrollArea,
} from "../../design/primitives/Popover";
import menu from "../../design/primitives/popover.module.css";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { PermissionMode } from "../../protocol/generated/PermissionMode";
import { showError } from "../../shell/toasts";
import { useSetting } from "../settings/settingsStore";
import { availability, groupAgents, visibleAdapters } from "./catalog";
import { agentStore } from "./AgentUI";
import type { AgentUI } from "./AgentUI";
import { RoutingHint } from "./RoutingActions";
import styles from "./picker.module.css";
import { CapabilityList } from "./SessionDetails";
import { capabilityRows } from "./sessionFacts";

const searchThreshold = 8;

function Row({
  selected,
  disabled,
  icon,
  label,
  description,
  danger,
  trail,
  onChoose,
}: {
  selected?: boolean;
  disabled?: boolean;
  icon?: ReactNode;
  label: string;
  description?: ReactNode;
  danger?: boolean;
  trail?: ReactNode;
  onChoose(): void;
}) {
  return (
    <div className={styles.row}>
      <button
        type="button"
        role="menuitemradio"
        aria-checked={!!selected}
        aria-disabled={disabled || undefined}
        className={menu.item}
        data-picker-item=""
        data-described={!!description}
        tabIndex={-1}
        onPointerMove={(event) => {
          if (!disabled) event.currentTarget.focus({ preventScroll: true });
        }}
        onClick={() => {
          if (!disabled) onChoose();
        }}
      >
        {icon && (
          <span className={menu.icon} aria-hidden="true">
            {icon}
          </span>
        )}
        <span className={menu.text}>
          <span className={menu.label}>
            {label}
            {danger && (
              <span className={styles.danger}>
                <TriangleAlert size={12} aria-hidden="true" /> Dangerous
              </span>
            )}
          </span>
          {description && (
            <span className={menu.description}>{description}</span>
          )}
        </span>
        {selected && <Check className={menu.check} aria-hidden="true" />}
      </button>
      {trail && <span className={styles.rowAction}>{trail}</span>}
    </div>
  );
}

/** Agent, model and mode for the composer, in one popover. */
export function AgentPicker({
  ui,
  session,
  running,
  draftLabel,
  open,
  onOpenChange,
  setMode,
}: {
  ui: AgentUI;
  session: AgentSession | undefined;
  running: boolean;
  draftLabel: string;
  open: boolean;
  onOpenChange(open: boolean): void;
  setMode(id: string): Promise<void>;
}) {
  const { adapters, sessionOptions } = agentStore();
  const showCli = useSetting("agents.showCliIntegrations");
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const [filter, setFilter] = useState("");
  const [custom, setCustom] = useState<string>();
  const [showMore, setShowMore] = useState(false);
  const [showCapabilities, setShowCapabilities] = useState(false);
  const surface = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  // Opened by the "Agent Options" command rather than a click.
  useLayoutEffect(() => {
    if (open && !anchor) setAnchor(trigger.current);
  }, [open, anchor]);
  const adapter = adapters.find(
    ({ descriptor }) => descriptor.id === session?.adapterId,
  );
  const descriptor = adapter?.descriptor;
  const isAcp = descriptor?.kind === "acp" || sessionOptions !== undefined;
  const fresh = !!session && session.lastSeq === 0 && !running;
  const agents = useMemo(() => {
    const list = visibleAdapters(adapters, showCli);
    // A session on a hidden CLI integration keeps its own row.
    if (adapter && !list.includes(adapter)) list.unshift(adapter);
    return groupAgents(list, adapter?.descriptor.id);
  }, [adapters, showCli, adapter]);
  const models = isAcp
    ? (sessionOptions?.models ?? []).map((model) => ({
        id: model.id,
        name: model.name,
      }))
    : (descriptor?.modelSuggestions ?? []).map((id) => ({ id, name: id }));
  const shownModels = filter.trim()
    ? models.filter(({ id, name }) =>
        `${name} ${id}`.toLowerCase().includes(filter.trim().toLowerCase()),
      )
    : models;
  const modes: PermissionMode[] =
    sessionOptions?.permissionModes ?? descriptor?.permissionModes ?? [];
  const efforts = sessionOptions?.efforts ?? [];
  const unavailable = capabilityRows(
    descriptor?.capabilities.manifest,
    sessionOptions?.capabilities,
  )
    .filter(({ support }) => support === "unsupported")
    .map(({ label }) => label);
  // A native CLI's model names are not a list it reported.
  const suggestedOnly =
    !isAcp &&
    models.length > 0 &&
    descriptor?.capabilities.manifest?.modelDiscovery === "unsupported";
  const modelName =
    models.find(({ id }) => id === session?.model)?.name ??
    (session?.model || "Default");
  const agentName = descriptor?.name ?? session?.adapterId ?? draftLabel;

  async function update(value: Parameters<AgentUI["update"]>[0]) {
    try {
      await ui.update(value);
    } catch (error) {
      showError(error);
    }
  }

  function chooseAgent(item: AgentAdapterInfo) {
    if (!session || item.descriptor.id === session.adapterId) return;
    void update({ sessionId: session.id, adapterId: item.descriptor.id });
  }
  function chooseModel(model: string) {
    if (!session) return;
    returnFocusFrom(surface.current);
    onOpenChange(false);
    if (model !== (session.model ?? ""))
      void update({ sessionId: session.id, model });
  }

  function agentRow(item: AgentAdapterInfo) {
    if (!session) return null;
    const state = availability(item);
    const current = item.descriptor.id === session.adapterId;
    const usable = item.status.installed && (fresh || current);
    return (
      <Row
        key={item.descriptor.id}
        icon={<Bot size={16} />}
        label={item.descriptor.name}
        description={state.text}
        selected={current}
        disabled={!usable}
        onChoose={() => chooseAgent(item)}
        trail={
          state.kind === "install" ? (
            <button
              type="button"
              className={menu.inlineAction}
              onClick={() => void ui.installAdapter(item).catch(showError)}
            >
              Install
            </button>
          ) : state.kind === "signIn" &&
            ["cursor-acp", "devin-acp", "claude-code", "codex"].includes(
              item.descriptor.id,
            ) ? (
            <button
              type="button"
              className={menu.inlineAction}
              onClick={() => void ui.signIn(item).catch(showError)}
            >
              Sign in
            </button>
          ) : undefined
        }
      />
    );
  }

  function keys(event: KeyboardEvent<HTMLDivElement>) {
    const items = [
      ...(surface.current?.querySelectorAll<HTMLElement>(
        "[data-picker-item]:not([aria-disabled='true'])",
      ) ?? []),
    ];
    const at = items.indexOf(document.activeElement as HTMLElement);
    let next: HTMLElement | undefined;
    if (event.key === "ArrowDown")
      next = items[Math.min(items.length - 1, at + 1)];
    else if (event.key === "ArrowUp") next = items[Math.max(0, at - 1)];
    else if (event.key === "Home") next = items[0];
    else if (event.key === "End") next = items.at(-1);
    else if (event.key === "PageDown")
      next = items[Math.min(items.length - 1, at + 8)];
    else if (event.key === "PageUp") next = items[Math.max(0, at - 8)];
    else return;
    if (
      event.target instanceof HTMLInputElement &&
      event.key.startsWith("Home")
    )
      return;
    event.preventDefault();
    next?.focus();
    next?.scrollIntoView?.({ block: "nearest" });
  }

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className={styles.trigger}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`Agent options: ${agentName} · ${modelName}`}
        onClick={(event) => {
          setAnchor(event.currentTarget);
          setFilter("");
          setCustom(undefined);
          setShowMore(false);
          setShowCapabilities(false);
          onOpenChange(!open);
        }}
      >
        <span>
          {agentName} · {modelName}
        </span>
        <ChevronDown size={14} aria-hidden="true" />
      </button>
      <Popover
        open={open && !!session}
        anchor={anchor}
        placement="top-start"
        role="menu"
        label="Agent options"
        className={styles.popover}
        surfaceRef={surface}
        onClose={() => onOpenChange(false)}
        onKeyDown={keys}
        initialFocus={() =>
          surface.current?.querySelector<HTMLElement>(
            "[data-picker-item][aria-checked='true'], [data-picker-item]",
          )
        }
      >
        {session && (
          <ScrollArea className={styles.body}>
            <div className={menu.section}>Agent</div>
            {agents.usable.map(agentRow)}
            {agents.more.length > 0 && (
              <>
                <button
                  type="button"
                  className={menu.item}
                  data-picker-item=""
                  aria-expanded={showMore}
                  tabIndex={-1}
                  onPointerMove={(event) =>
                    event.currentTarget.focus({ preventScroll: true })
                  }
                  onClick={() => setShowMore((value) => !value)}
                >
                  <span className={menu.icon} aria-hidden="true">
                    {showMore ? (
                      <ChevronDown size={16} />
                    ) : (
                      <ChevronRight size={16} />
                    )}
                  </span>
                  <span className={menu.text}>
                    <span className={menu.label}>More agents</span>
                    <span className={menu.description}>
                      {agents.more.length} not installed
                    </span>
                  </span>
                </button>
                {showMore && agents.more.map(agentRow)}
              </>
            )}
            {!fresh && (
              <p className={styles.note}>
                The agent is fixed once a conversation has started.
              </p>
            )}
            {descriptor && (
              <>
                <button
                  type="button"
                  className={menu.item}
                  data-picker-item=""
                  aria-expanded={showCapabilities}
                  tabIndex={-1}
                  onPointerMove={(event) =>
                    event.currentTarget.focus({ preventScroll: true })
                  }
                  onClick={() => setShowCapabilities((value) => !value)}
                >
                  <span className={menu.icon} aria-hidden="true">
                    {showCapabilities ? (
                      <ChevronDown size={16} />
                    ) : (
                      <ChevronRight size={16} />
                    )}
                  </span>
                  <span className={menu.text}>
                    <span className={menu.label}>
                      Capabilities of {descriptor.name}
                    </span>
                    <span className={menu.description}>
                      {unavailable.length
                        ? `Unavailable: ${unavailable.join(", ")}`
                        : "Nothing reported unavailable"}
                    </span>
                  </span>
                </button>
                {showCapabilities && (
                  <div className={styles.note}>
                    <CapabilityList
                      manifest={descriptor.capabilities.manifest}
                      settled={sessionOptions?.capabilities}
                    />
                  </div>
                )}
              </>
            )}
            <div className={menu.separator} role="separator" />
            <div className={menu.section}>
              {suggestedOnly ? "Suggested models" : "Model"}
            </div>
            {suggestedOnly && (
              <p className={styles.note}>
                This CLI does not report its models. These names are
                suggestions; use another model to enter any ID.
              </p>
            )}
            {models.length > searchThreshold && (
              <label className={menu.search}>
                <Search size={14} aria-hidden="true" />
                <input
                  aria-label="Search models"
                  placeholder="Search models"
                  value={filter}
                  data-picker-item=""
                  onChange={(event) => setFilter(event.target.value)}
                />
              </label>
            )}
            {!isAcp && (
              <Row
                label="Default"
                description="The agent's own default model"
                selected={!session.model}
                disabled={running}
                onChoose={() => chooseModel("")}
              />
            )}
            {shownModels.map((model) => (
              <Row
                key={model.id}
                label={model.name}
                description={model.name !== model.id ? model.id : undefined}
                selected={model.id === (session.model ?? "")}
                disabled={running}
                onChoose={() => chooseModel(model.id)}
              />
            ))}
            {isAcp && !models.length && (
              <p className={styles.note}>
                This agent has not reported its models yet.
              </p>
            )}
            {!isAcp &&
              descriptor &&
              (custom === undefined ? (
                <Row
                  label="Use another model…"
                  disabled={running}
                  onChoose={() => setCustom(session.model ?? "")}
                />
              ) : (
                <form
                  className={menu.search}
                  onSubmit={(event) => {
                    event.preventDefault();
                    chooseModel(custom.trim());
                  }}
                >
                  <input
                    autoFocus
                    aria-label="Model ID"
                    placeholder="Model ID, then Enter"
                    value={custom}
                    onChange={(event) => setCustom(event.target.value)}
                  />
                </form>
              ))}
            {efforts.length > 0 && (
              <>
                <div className={menu.separator} role="separator" />
                <div className={menu.section}>Reasoning effort</div>
                {efforts.map((effort) => (
                  <Row
                    key={effort.id}
                    label={effort.name}
                    selected={
                      effort.id ===
                      (session.effort ?? sessionOptions?.effort ?? "")
                    }
                    disabled={running}
                    onChoose={() => {
                      returnFocusFrom(surface.current);
                      onOpenChange(false);
                      void update({ sessionId: session.id, effort: effort.id });
                    }}
                  />
                ))}
              </>
            )}
            {modes.length > 0 && (
              <>
                <div className={menu.separator} role="separator" />
                <div className={menu.section}>Mode</div>
                {modes.map((mode) => (
                  <Row
                    key={mode.id}
                    label={mode.label}
                    description={mode.description || undefined}
                    danger={mode.dangerous}
                    selected={mode.id === session.permissionMode}
                    disabled={running || (isAcp && modes.length < 2)}
                    onChoose={() => {
                      returnFocusFrom(surface.current);
                      onOpenChange(false);
                      void setMode(mode.id).catch(showError);
                    }}
                  />
                ))}
              </>
            )}
            {fresh && (
              <div className={styles.routing}>
                <RoutingHint key={session.id} ui={ui} session={session} />
              </div>
            )}
          </ScrollArea>
        )}
      </Popover>
    </>
  );
}
