import { AppMark } from "../../design/AppMark";
import { Greeting } from "../chat/ChatChrome";
import { useText } from "../voice/strings";
import { Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Button, IconButton } from "../../design/primitives/controls";
import type { HostConnection } from "../../host/connection";
import type { Workspace } from "../../protocol/generated/Workspace";
import { registerCommand, runCommand } from "../../shell/commands";
import { useShortcut } from "../../shell/keybindings";
import { showError } from "../../shell/toasts";
import styles from "./workspace.module.css";

function RecentRow({
  workspace,
  open,
  forget,
}: {
  workspace: Workspace;
  open(path: string): Promise<void>;
  forget(id: string): Promise<void>;
}) {
  const { id, name, rootPath, missing } = workspace;
  const openId = `workspace.openRecent.${id}`;
  const forgetId = `workspace.forgetRecent.${id}`;
  useEffect(() => {
    const stopOpen = registerCommand({
      category: "Workspace",
      id: openId,
      title: `Open ${name}`,
      when: () => !missing,
      run: () => open(rootPath),
    });
    const stopForget = registerCommand({
      category: "Workspace",
      id: forgetId,
      title: `Forget ${name}`,
      when: () => !!missing,
      run: () => forget(id),
    });
    return () => {
      stopOpen();
      stopForget();
    };
  }, [openId, forgetId, id, name, rootPath, missing, open, forget]);

  const description = (
    <>
      <span>
        {name}
        {missing && <span className={styles.missingLabel}>missing</span>}
      </span>
      <code title={rootPath}>{rootPath}</code>
    </>
  );
  return (
    <li className={styles.recentItem}>
      {missing ? (
        <>
          <span className={styles.missing}>{description}</span>
          <IconButton
            label={`Forget ${name}`}
            onClick={() => void runCommand(forgetId)}
          >
            <Trash2 size={14} />
          </IconButton>
        </>
      ) : (
        <button
          className={styles.recentButton}
          onClick={() => void runCommand(openId)}
        >
          {description}
        </button>
      )}
    </li>
  );
}

export function Welcome({
  host,
  open,
  chat = false,
}: {
  host: HostConnection;
  chat?: boolean;
  open(path: string): Promise<void>;
}) {
  const tagline = useText("welcome.tagline");
  const openFolder = useText("welcome.openFolder");
  const recent = useText("welcome.recent");
  const noRecent = useText("welcome.noRecent");
  const binding = useShortcut("workspace.openFolder");
  const [recents, setRecents] = useState<Workspace[]>();
  useEffect(() => {
    let mounted = true;
    void host
      .call("workspace.recent", {})
      .then(({ workspaces }) => {
        if (mounted) setRecents(workspaces);
      })
      .catch(showError);
    return () => {
      mounted = false;
    };
  }, [host]);

  async function forget(id: string) {
    try {
      await host.call("workspace.forget", { id });
      setRecents((items) => items?.filter((item) => item.id !== id));
    } catch (error) {
      showError(error);
    }
  }

  return (
    <div className={styles.welcome} data-chat={chat}>
      {chat ? (
        <Greeting welcome />
      ) : (
        <h1>
          <AppMark size={32} /> Viscosity Code
        </h1>
      )}
      <p className={styles.description}>
        {chat ? "Open a folder to start working with an agent." : tagline}
      </p>
      <Button
        variant="primary"
        onClick={() => void runCommand("workspace.openFolder")}
      >
        {openFolder} {binding && <kbd>{binding}</kbd>}
      </Button>
      <Button onClick={() => void runCommand("share.join")}>
        Join a session
      </Button>
      <section className={styles.recent} aria-labelledby="recent-heading">
        <h2 id="recent-heading">{recent}</h2>
        {recents?.length === 0 && <p>{noRecent}</p>}
        {!!recents?.length && (
          <ul>
            {recents.map((workspace) => (
              <RecentRow
                key={workspace.id}
                workspace={workspace}
                open={open}
                forget={forget}
              />
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
