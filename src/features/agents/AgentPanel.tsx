import { RelevantFiles } from "../intelligence/RelevantFiles";
import { useMemory } from "../intelligence/Memory";
import { renderMemory } from "../intelligence/model";
import { useEnvironment } from "../environments/settings";
import { defaultAdapter } from "./defaultAdapter";
import { visibleAdapters } from "./catalog";
import { AgentPicker } from "./AgentPicker";
import { useSetting } from "../settings/settingsStore";
import { Greeting } from "../chat/ChatChrome";
import { useAction } from "../../shell/useAction";
import { ReplayDialog } from "../replay/ReplayDialog";
import {
  HandoffCard,
  HandoffHistory,
  RoutingHint,
  SwitchAgent,
} from "./RoutingActions";
import type { RoutingResult } from "../../protocol/generated/RoutingResult";
import { stackStore } from "../stack/StackUI";
import { ArrowUp, Ellipsis, Plus, Square, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import {
  Button,
  IconButton,
  TextInput,
} from "../../design/primitives/controls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import { showMenu } from "../../design/primitives/Menu";
import { Select } from "../../design/primitives/settingsControls";
import type { ContextItem } from "../../protocol/generated/ContextItem";
import { registerCommand, runCommand } from "../../shell/commands";
import { setContext } from "../../shell/contexts";
import { showError } from "../../shell/toasts";
import { editorStore } from "../editor/documents";
import { fileName } from "../editor/groups";
import { useText } from "../voice/strings";
import { agentStore } from "./AgentUI";
import type { AgentUI } from "./AgentUI";
import { AgentConversation } from "./AgentConversation";
import { displayAgentPath } from "./agentPaths";
import { contextUsage } from "./conversation";
import { codeshareStore, isCodeshareGuest } from "../codeshare/store";
import {
  GuestComposer,
  ProposalCards,
  SessionShareToggle,
} from "../codeshare/SharedSessions";
import styles from "./agents.module.css";
import { SessionFacts } from "./SessionDetails";
import { SessionDecisions } from "../audit/AuditLog";
import { lifecycleText, usageNote } from "./sessionFacts";
import { limitKey, limitText } from "../stack/usageModel";

export function AgentStatusBar() {
  const { selected, adapters, events, recovering } = agentStore();
  const limit = stackStore((state) => {
    if (!selected) return undefined;
    const reports = state.limits.filter(
      (item) => item.adapterId === limitKey(selected.adapterId),
    );
    return reports.find((item) => item.current) ?? reports[0];
  });
  if (!selected) return null;
  const descriptor = adapters.find(
    ({ descriptor }) => descriptor.id === selected.adapterId,
  )?.descriptor;
  const label = descriptor?.name ?? selected.adapterId;
  // Only the agent's own account's reports: an ACP variant shares its CLI's account.
  const acp = descriptor?.kind === "acp";
  return (
    <>
      <span>
        {label} · {selected.model || "Default"}
      </span>
      <span>{lifecycleText(selected, recovering)}</span>
      <span>ctx {contextUsage(events)}</span>
      {limit ? (
        <span title={limitText(limit, label)}>
          {limit.window}:{" "}
          {limit.current ? (limit.status ?? "Unavailable") : "Unavailable"}
        </span>
      ) : (
        acp && <span>{usageNote(descriptor?.capabilities.manifest)}</span>
      )}
    </>
  );
}

export function AgentPanel({
  ui,
  chat = false,
  server,
}: {
  ui: AgentUI;
  chat?: boolean;
  /** The name of the attached server this panel's sessions run on; absent when local. */
  server?: string;
}) {
  const {
    selected,
    adapters,
    events,
    error,
    fetching,
    sessionOptions,
    policy,
    recovering,
  } = agentStore();
  const editorLayout = editorStore((state) => state.layout);
  const guest = codeshareStore((state) => state.controller?.guest === true);
  const selectionSize = editorStore((state) => state.status?.selected ?? 0);
  const [replay, setReplay] = useState(false);
  const [prompt, setPrompt] = useState("");
  const [items, setItems] = useState<
    Exclude<ContextItem, { kind: "projectMemory" }>[]
  >([]);
  const [findRelevant, setFindRelevant] = useState(false);
  const [previewMemory, setPreviewMemory] = useState(false);
  const [omitMemory, setOmitMemory] = useState(false);
  const enabledMemory = useSetting("agents.includeProjectMemory");
  const memory = useMemory(
    ui.editor,
    ui.editor.indexAvailable && enabledMemory,
  ).filter(({ enabled }) => enabled);
  const memoryText = renderMemory(memory);
  const attachMemory = !!memory.length && !!memoryText && !omitMemory;
  useEffect(() => {
    if (!enabledMemory) setOmitMemory(false);
  }, [enabledMemory]);
  const [instructions, setInstructions] = useState<string>();
  const [offer, setOffer] = useState<{
    result: RoutingResult;
    manual: boolean;
    sourceId: string;
  }>();
  const [sending, setSending] = useState(false);
  const newChat = useText("agents.newChat");
  const empty = useText("agents.empty");
  const idePlaceholder = useText("agents.input.placeholder");
  const chatPlaceholder = useText("chat.composer.placeholder");
  const placeholder = chat ? chatPlaceholder : idePlaceholder;
  const [picker, setPicker] = useState(false);
  const running =
    selected?.status === "running" || selected?.status === "awaitingPermission";
  const greeting =
    chat &&
    (!selected || (!events.length && selected.lastSeq === 0 && !running));
  const adapter = adapters.find(
    ({ descriptor }) => descriptor.id === selected?.adapterId,
  )?.descriptor;
  const apiAccountId = selected?.adapterId.startsWith("api:")
    ? selected.adapterId.slice(4)
    : undefined;
  const apiAccount = stackStore((state) =>
    state.accounts.find(({ id }) => id === apiAccountId),
  );
  const configuredAdapter = useSetting("agents.defaultAdapter");
  const preferredAdapter =
    useEnvironment()?.preferredAgent ?? configuredAdapter;
  const showCli = useSetting("agents.showCliIntegrations");
  const draftAdapter = defaultAdapter(adapters, preferredAdapter, showCli)
    ?.descriptor.name;
  const isAcp = adapter?.kind === "acp" || sessionOptions !== undefined;
  const modes =
    sessionOptions?.permissionModes ?? adapter?.permissionModes ?? [];
  const models = sessionOptions?.models ?? [];
  function adapterLabel(id: string) {
    const name = adapters.find(({ descriptor }) => descriptor.id === id)
      ?.descriptor.name;
    if (!name) return id;
    return adapters.filter(({ descriptor }) => descriptor.name === name)
      .length > 1
      ? `${name} (${id})`
      : name;
  }
  const sessionId = selected?.id;
  const previousSession = useRef(sessionId);

  // Same text as vc_agents::handoff::CONTINUE_PROMPT: a chained handoff skips it.
  const prefilled =
    selected?.handoffFrom && selected.lastSeq === 0
      ? "Continue from the handoff above."
      : "";
  useEffect(() => {
    const startingChat = chat && !previousSession.current && !!sessionId;
    previousSession.current = sessionId;
    if (startingChat && !prefilled) return;
    setPrompt(prefilled);
    setItems([]);
    setOmitMemory(false);
    setInstructions(undefined);
    setReplay(false);
  }, [chat, sessionId, prefilled]);
  const draftRequest = agentStore((state) => state.preparedDraft);
  useEffect(() => {
    if (!draftRequest) return;
    setPrompt(draftRequest.text);
    agentStore.setState({ preparedDraft: undefined });
  }, [draftRequest]);

  useEffect(() => {
    const stop = registerCommand({
      id: "agents.instructions",
      title: "Instructions",
      category: "Agents",
      hidden: true,
      when: () => (chat || !!sessionId) && !running,
      run: async () => {
        if (!sessionId) await ui.create();
        const session = agentStore.getState().selected;
        if (session) setInstructions(session.instructions ?? "");
      },
    });
    return stop;
  }, [chat, sessionId, running, ui]);

  useEffect(
    () =>
      registerCommand({
        id: "agents.handoff.manual",
        title: "Hand Off to Another Agent…",
        category: "Agents",
        // Any session, after an error too; only a running turn has to finish first.
        when: () => {
          const status = agentStore.getState().selected?.status;
          return (
            !!status &&
            status !== "running" &&
            status !== "awaitingPermission" &&
            !isCodeshareGuest()
          );
        },
        run: async () => {
          const source = agentStore.getState().selected;
          if (!source) return;
          try {
            const result = await ui.switchOffer(source, true);
            setOffer({ result, manual: true, sourceId: source.id });
          } catch (error) {
            showError(error);
          }
        },
      }),
    [ui],
  );
  useEffect(
    () =>
      registerCommand({
        id: "agents.handoff.switch",
        title: "Hand Off To…",
        category: "Agents",
        hidden: true,
        when: () => agentStore.getState().policy?.fallback.offer === true,
        run: async () => {
          const source = agentStore.getState().selected;
          if (!source) return;
          try {
            const result = await ui.switchOffer(source, false);
            setOffer({ result, manual: false, sourceId: source.id });
          } catch (error) {
            showError(error);
          }
        },
      }),
    [ui],
  );

  useEffect(
    () =>
      registerCommand({
        id: "agents.replay.export",
        title: "Export Replay (HTML)…",
        category: "Agents",
        hidden: true,
        when: () => !!agentStore.getState().selected,
        run: () => setReplay(true),
      }),
    [],
  );
  useEffect(() => () => setContext("agentPanelFocus", false), []);

  async function send() {
    if (sending || running || !prompt.trim()) return;
    setSending(true);
    try {
      if (!selected && chat) await ui.create();
      const context: ContextItem[] = attachMemory
        ? [
            ...items,
            {
              kind: "projectMemory",
              itemIds: memory.map(({ id }) => id),
              text: memoryText,
            },
          ]
        : items;
      if (await ui.send(prompt, context)) {
        setPrompt("");
        setItems([]);
        setOmitMemory(false);
      } else setPrompt(prompt);
    } catch (error) {
      setPrompt(prompt);
      showError(error);
    } finally {
      setSending(false);
    }
  }

  function attach(selection: boolean) {
    const item = ui.editor.agentContext(selection);
    if (item)
      setItems((previous) => [
        ...previous.filter(
          (old) => old.kind !== item.kind || old.path !== item.path,
        ),
        item,
      ]);
  }

  async function update(value: Parameters<AgentUI["update"]>[0]) {
    try {
      await ui.update(value);
    } catch (error) {
      showError(error);
    }
  }

  async function setMode(id: string) {
    const mode = modes.find((mode) => mode.id === id);
    if (!mode || !selected || mode.id === selected.permissionMode) return;
    if (
      mode.dangerous &&
      (await confirm({
        title: `Use ${mode.label} mode?`,
        body: mode.description,
        cancelId: "cancel",
        actions: [
          { id: "allow", label: "Use mode", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
      })) !== "allow"
    )
      return;
    await update({ sessionId: selected.id, permissionMode: mode.id });
  }

  const hasFile = editorLayout.groups.some(
    ({ activePath }) => !!activePath && activePath !== "settings:",
  );
  useEffect(
    () =>
      registerCommand({
        id: "agents.findRelevantFiles",
        title: "Find Relevant Files…",
        category: "Agents",
        when: () => ui.editor.indexAvailable,
        run: () => setFindRelevant(true),
      }),
    [ui],
  );
  const addFile = useAction(
    "agents.attachFile",
    "Add Active File",
    "Agents",
    () => attach(false),
    !hasFile,
  );
  const addSelection = useAction(
    "agents.attachSelection",
    "Add Selection",
    "Agents",
    () => attach(true),
    !selectionSize,
  );
  const stop = useAction(
    "agents.stopTurn",
    "Stop",
    "Agents",
    () => ui.cancel(),
    !running,
  );
  useAction("agents.chooseOptions", "Agent Options", "Agents", async () => {
    if (!selected) await ui.create();
    setPicker(!picker);
  });
  const currentAdapter = adapters.find(
    ({ descriptor }) => descriptor.id === selected?.adapterId,
  );
  const adapterChoices = [
    ...(currentAdapter ? [currentAdapter] : []),
    ...visibleAdapters(adapters, showCli).filter(
      (item) => item !== currentAdapter,
    ),
  ];
  const options = selected ? (
    <div className={styles.options}>
      <div
        className={styles.headerAdapter}
        title={
          isAcp
            ? "ACP · Uses the Agent Client Protocol over local stdio"
            : "native CLI · Runs the installed vendor command-line client locally"
        }
      >
        {selected.lastSeq === 0 && !running ? (
          <Select
            label="Adapter"
            value={selected.adapterId}
            options={adapterChoices.map(({ descriptor }) => descriptor.id)}
            format={adapterLabel}
            onChange={(adapterId) =>
              void update({ sessionId: selected.id, adapterId })
            }
          />
        ) : (
          <span>
            {adapter?.name ??
              (apiAccountId ? "API account unavailable" : selected.adapterId)}
          </span>
        )}
      </div>
      {isAcp && models.length > 0 ? (
        <div className={styles.model}>
          <Select
            label="Model"
            value={selected.model ?? ""}
            options={models.map(({ id }) => id)}
            format={(id) =>
              models.find((model) => model.id === id)?.name ?? "Agent default"
            }
            disabled={running}
            onChange={(model) => void update({ sessionId: selected.id, model })}
          />
        </div>
      ) : (
        <>
          <TextInput
            className={styles.model}
            aria-label="Model"
            key={selected.model ?? "default"}
            defaultValue={isAcp ? "" : (selected.model ?? "")}
            placeholder={isAcp ? "Agent default" : "Default"}
            list="agent-models"
            disabled={running || isAcp}
            onBlur={(event) => {
              const model = event.currentTarget.value.trim();
              if (model !== (selected.model ?? ""))
                void update({ sessionId: selected.id, model });
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") event.currentTarget.blur();
            }}
          />
          <datalist id="agent-models">
            {adapter?.modelSuggestions.map((model) => (
              <option key={model} value={model} />
            ))}
          </datalist>
        </>
      )}
      {!!sessionOptions?.efforts?.length && (
        <div className={styles.headerMode}>
          <Select
            disabled={running}
            label="Reasoning effort"
            value={selected.effort ?? sessionOptions.effort ?? ""}
            options={sessionOptions.efforts.map(({ id }) => id)}
            format={(id) =>
              sessionOptions.efforts.find((effort) => effort.id === id)?.name ??
              "Agent default"
            }
            onChange={(effort) =>
              void update({ sessionId: selected.id, effort })
            }
          />
        </div>
      )}
      {adapter && (
        <div className={styles.headerMode}>
          <Select
            disabled={running || (isAcp && modes.length < 2)}
            label="Permission mode"
            value={selected.permissionMode}
            options={modes.map(({ id }) => id)}
            format={(id) => modes.find((mode) => mode.id === id)?.label ?? id}
            onChange={(mode) => void setMode(mode).catch(showError)}
          />
        </div>
      )}
    </div>
  ) : null;
  const notices = apiAccountId ? (
    <span className={styles.muted}>
      API chat: this agent cannot read or edit files or run commands.
      {apiAccount?.metered && " Usage is billed by the provider."}
      {!apiAccount?.enabled && " API account unavailable."}
    </span>
  ) : (
    adapter &&
    !adapter.capabilities.permissionPrompts && (
      <span className={styles.muted}>
        This CLI does not offer interactive permission prompts.
      </span>
    )
  );
  const composer = (
    <div className={styles.composerHost}>
      <form
        className={styles.composer}
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <div className={styles.actions}>
          {attachMemory && (
            <span className={styles.chip}>
              <button type="button" onClick={() => setPreviewMemory(true)}>
                Project memory ({memory.length} items)
              </button>
              <IconButton
                size="sm"
                label="Remove project memory attachment"
                onClick={() => setOmitMemory(true)}
              >
                <X size={12} />
              </IconButton>
            </span>
          )}
          {items.map((item, index) => (
            <span className={styles.chip} key={index} title={item.path}>
              {displayAgentPath(ui.editor.workspace.rootPath, item.path)}
              {item.kind === "selection"
                ? `:${item.startLine}-${item.endLine}`
                : ""}
              <IconButton
                size="sm"
                label={`Remove ${fileName(item.path)} context`}
                onClick={() =>
                  setItems((before) => before.filter((_, at) => at !== index))
                }
              >
                <X size={12} />
              </IconButton>
            </span>
          ))}
          {!chat && (
            <>
              {ui.editor.indexAvailable && (
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => void runCommand("agents.findRelevantFiles")}
                >
                  Find Relevant Files…
                </Button>
              )}
              <Button
                size="sm"
                variant="ghost"
                disabled={
                  !editorLayout.groups.some(
                    ({ activePath }) =>
                      !!activePath && activePath !== "settings:",
                  )
                }
                onClick={addFile}
              >
                Add Active File
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={!selectionSize}
                onClick={addSelection}
              >
                Add Selection
              </Button>
            </>
          )}
        </div>
        <textarea
          aria-label={placeholder}
          placeholder={placeholder}
          value={prompt}
          onChange={(event) => setPrompt(event.target.value)}
          onKeyDown={(event) => {
            if (
              event.key === "Enter" &&
              !event.shiftKey &&
              !event.ctrlKey &&
              !event.metaKey &&
              !event.nativeEvent.isComposing
            ) {
              event.preventDefault();
              void send();
            }
          }}
        />
        <div className={styles.composerBottom}>
          {chat && (
            <div className={styles.composerTools}>
              <IconButton
                label="Add context"
                onClick={(event) =>
                  showMenu({ anchor: event.currentTarget }, [
                    { command: "agents.attachFile" },
                    { command: "agents.attachSelection" },
                    { command: "agents.findRelevantFiles" },
                    { command: "agents.instructions" },
                  ])
                }
              >
                <Plus size={16} />
              </IconButton>
              <AgentPicker
                ui={ui}
                session={selected}
                running={!!running}
                draftLabel={draftAdapter ?? "Agent"}
                open={picker}
                onOpenChange={(next) => {
                  if (next && !selected)
                    void ui
                      .create()
                      .then(() => setPicker(true))
                      .catch(showError);
                  else setPicker(next);
                }}
                setMode={setMode}
              />
            </div>
          )}
          {!chat && error && (
            <p className={styles.error} role="alert">
              {error}
            </p>
          )}
          <button
            type={running ? "button" : "submit"}
            className={styles.send}
            data-running={!!running}
            aria-label={running ? "Stop" : "Send"}
            data-tooltip={running ? "Stop" : "Send"}
            disabled={!running && (sending || !prompt.trim())}
            onClick={running ? stop : undefined}
          >
            <ArrowUp className={styles.sendIcon} size={16} aria-hidden="true" />
            <Square
              className={styles.stopIcon}
              size={12}
              fill="currentColor"
              aria-hidden="true"
            />
          </button>
        </div>
      </form>
      {chat && (error || notices) && (
        <div className={styles.composerNotice}>
          {error && <p role="alert">{error}</p>}
          {notices}
        </div>
      )}
    </div>
  );

  return (
    <section
      aria-label="Agent panel"
      className={styles.panel}
      data-chat={chat}
      data-greeting={greeting}
      onFocusCapture={() => setContext("agentPanelFocus", true)}
      onBlurCapture={(event) => {
        if (
          !(event.relatedTarget instanceof Node) ||
          !event.currentTarget.contains(event.relatedTarget)
        )
          setContext("agentPanelFocus", false);
      }}
    >
      {findRelevant && (
        <RelevantFiles
          editor={ui.editor}
          draft={prompt}
          close={() => setFindRelevant(false)}
          add={(paths) =>
            setItems((before) => [
              ...before,
              ...paths
                .filter(
                  (path) =>
                    !before.some(
                      (item) => item.path === path && item.kind === "file",
                    ),
                )
                .map((path) => ({ kind: "file" as const, path })),
            ])
          }
        />
      )}
      {previewMemory && (
        <ModalFrame
          label="Review Project Memory Attachment"
          cancel={() => setPreviewMemory(false)}
        >
          <div className={styles.instructions}>
            <h2>Project memory ({memory.length} items)</h2>
            <pre className={styles.memoryPreview}>{memoryText}</pre>
            <Button onClick={() => setPreviewMemory(false)}>
              Back to draft
            </Button>
          </div>
        </ModalFrame>
      )}

      {!selected && chat ? (
        <>
          <Greeting />
          {composer}
        </>
      ) : !selected ? (
        <div className={styles.empty}>
          <p>{fetching ? "Loading conversation…" : empty}</p>
          <Button
            variant="primary"
            onClick={() => void runCommand("agents.newChat")}
          >
            <Plus size={14} />
            {newChat}
          </Button>
        </div>
      ) : (
        <>
          <header className={styles.panelHeader} hidden={greeting}>
            <div className={styles.titleRow}>
              <TextInput
                aria-label="Agent session title"
                key={selected.title}
                defaultValue={selected.title}
                disabled={running}
                onBlur={(event) => {
                  const value = event.currentTarget.value.trim();
                  if (value && value !== selected.title)
                    void update({ sessionId: selected.id, title: value });
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter") event.currentTarget.blur();
                }}
              />
              <SessionShareToggle session={selected} />
              {!guest && (
                <IconButton
                  size="sm"
                  label="Agent session options"
                  onClick={(event) =>
                    showMenu({ anchor: event.currentTarget }, [
                      { command: "agents.instructions" },
                      { command: "agents.replay.export" },
                      { command: "agents.handoff.manual" },
                    ])
                  }
                >
                  <Ellipsis size={15} />
                </IconButton>
              )}
            </div>
            {!chat && !guest && options}
            {!guest && (
              <SessionFacts
                session={selected}
                server={server}
                recovering={recovering}
                manifest={adapter?.capabilities.manifest}
                settled={sessionOptions?.capabilities}
              />
            )}
            {!chat && !guest && selected.lastSeq === 0 && !running && (
              <RoutingHint key={selected.id} ui={ui} session={selected} />
            )}
            {!chat && !guest && notices}
          </header>
          {replay && (
            <ReplayDialog
              session={selected}
              ui={ui}
              close={() => setReplay(false)}
            />
          )}
          <HandoffCard
            session={selected}
            target={adapter?.name ?? selected.adapterId}
          />
          {!guest && <HandoffHistory ui={ui} session={selected} />}
          {!guest && (
            <SessionDecisions host={ui.host} sessionId={selected.id} />
          )}
          {offer?.sourceId === selected.id && (
            <SwitchAgent
              ui={ui}
              source={selected}
              offer={offer}
              close={() => setOffer(undefined)}
            />
          )}
          {greeting && <Greeting />}
          {!greeting && (
            <AgentConversation
              key={selected.id}
              ui={ui}
              events={events}
              running={!!running}
              acp={isAcp}
              chat={chat}
              switchAgent={
                !running && policy?.fallback.offer
                  ? async () => {
                      await runCommand("agents.handoff.switch");
                    }
                  : undefined
              }
              earlier={() => ui.earlier()}
              prepareReview={setPrompt}
            />
          )}
          {!guest && <ProposalCards sessionId={selected.id} />}
          {guest ? (
            <GuestComposer
              session={selected}
              context={items}
              clearContext={() => setItems([])}
            />
          ) : (
            composer
          )}
          {greeting && !running && !chat && (
            <div className={styles.greetingHint}>
              <RoutingHint key={selected.id} ui={ui} session={selected} />
            </div>
          )}
          {instructions !== undefined && (
            <ModalFrame
              label="Instructions"
              cancel={() => setInstructions(undefined)}
            >
              <form
                className={styles.instructions}
                onSubmit={(event) => {
                  event.preventDefault();
                  void update({ sessionId: selected.id, instructions }).then(
                    () => setInstructions(undefined),
                  );
                }}
              >
                <h2>Instructions</h2>
                <textarea
                  aria-label="Session instructions"
                  rows={8}
                  data-initial-focus=""
                  value={instructions}
                  onChange={(event) => setInstructions(event.target.value)}
                />
                <div className={styles.actions}>
                  <Button onClick={() => setInstructions(undefined)}>
                    Cancel
                  </Button>
                  <Button type="submit" variant="primary">
                    Save
                  </Button>
                </div>
              </form>
            </ModalFrame>
          )}
        </>
      )}
    </section>
  );
}
