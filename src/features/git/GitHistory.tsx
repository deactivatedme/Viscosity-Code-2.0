import { useCallback, useEffect, useId, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { confirm } from "../../design/primitives/Dialog";
import { VirtualList } from "../../design/primitives/VirtualList";
import { HostError } from "../../host/connection";
import type { GitCommit } from "../../protocol/generated/GitCommit";
import type { GitDiffRefs } from "../../protocol/generated/GitDiffRefs";
import type { GitMergeCheck } from "../../protocol/generated/GitMergeCheck";
import type { GitWorktree } from "../../protocol/generated/GitWorktree";
import { showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import type { EditorSession } from "../editor/EditorSession";
import styles from "./history.module.css";

const PAGE = 100;

/** Commit detail: the files the commit changed against its first parent, each opening the
 * existing ref diff tab. */
function CommitDetail({
  editor,
  root,
  commit,
}: {
  editor: EditorSession;
  root: string;
  commit: GitCommit;
}) {
  const [diff, setDiff] = useState<GitDiffRefs | string>();
  const base = commit.parents[0];
  useEffect(() => {
    if (!base) return;
    let live = true;
    editor.connection
      .call("git.diffRefs", { root, base, head: commit.sha })
      .then((result) => live && setDiff(result))
      .catch(
        (error: unknown) => live && setDiff(HostError.from(error).message),
      );
    return () => {
      live = false;
    };
  }, [editor, root, base, commit.sha]);
  return (
    <section className={styles.detail} aria-label="Commit detail">
      <h3>{commit.subject}</h3>
      <p className={styles.muted}>
        <code>{commit.shortSha}</code> · {commit.author} ·{" "}
        {new Date(commit.date).toLocaleString()}
        {commit.parents.length > 1 && " · merge commit (against first parent)"}
      </p>
      {!base ? (
        <p className={styles.muted}>
          Changed files: Unavailable (first commit)
        </p>
      ) : diff === undefined ? null : typeof diff === "string" ? (
        <p className={styles.muted} role="alert">
          {diff}
        </p>
      ) : (
        <ul aria-label="Changed files" className={styles.files}>
          {diff.files.map((file) => (
            <li key={file.path}>
              <span data-status={file.status}>{file.status}</span>
              <button
                type="button"
                onClick={() =>
                  editor.openRefDiff({
                    root,
                    path: file.path,
                    original: file.origPath ?? file.path,
                    base,
                    head: commit.sha,
                  })
                }
              >
                {file.path}
              </button>
              <button
                type="button"
                className={styles.link}
                aria-label={`History of ${file.path}`}
                onClick={() => editor.openGitHistory(file.path)}
              >
                History
              </button>
            </li>
          ))}
          {diff.truncated && <li className={styles.muted}>List truncated.</li>}
        </ul>
      )}
    </section>
  );
}

/** Merge preview of two refs through `git merge-tree`: nothing in the repository changes. */
function MergePreview({
  editor,
  root,
}: {
  editor: EditorSession;
  root: string;
}) {
  const [ours, setOurs] = useState("HEAD");
  const [theirs, setTheirs] = useState("");
  const [result, setResult] = useState<GitMergeCheck | string>();
  // One per open history tab: two groups can each show one.
  const check = useAction(
    "git.history.mergePreview." + useId(),
    "Preview Merge of Two Refs",
    "Git",
    useCallback(async () => {
      setResult(undefined);
      try {
        setResult(
          await editor.connection.call("git.mergeCheck", {
            root,
            ours,
            theirs,
          }),
        );
      } catch (error) {
        setResult(HostError.from(error).message);
      }
    }, [editor, root, ours, theirs]),
    !ours.trim() || !theirs.trim(),
  );
  return (
    <section className={styles.panel} aria-label="Merge preview">
      <h3>Merge Preview</h3>
      <form
        className={styles.row}
        onSubmit={(event) => {
          event.preventDefault();
          check();
        }}
      >
        <TextInput
          aria-label="Merge into ref"
          value={ours}
          onChange={(event) => setOurs(event.target.value)}
        />
        <span>←</span>
        <TextInput
          aria-label="Merge from ref"
          placeholder="Branch or commit"
          value={theirs}
          onChange={(event) => setTheirs(event.target.value)}
        />
        <Button
          size="sm"
          type="submit"
          disabled={!ours.trim() || !theirs.trim()}
        >
          Preview
        </Button>
      </form>
      {result === undefined ? null : typeof result === "string" ? (
        <p className={styles.muted} role="alert">
          {result}
        </p>
      ) : result.clean ? (
        <p role="status">Merges cleanly.</p>
      ) : (
        <div role="status">
          <p>Conflicts in {result.conflicts.length} files:</p>
          <ul aria-label="Merge conflicts" className={styles.files}>
            {result.conflicts.map((path) => (
              <li key={path}>{path}</li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}

function WorktreeRow({
  editor,
  root,
  tree,
  reload,
}: {
  editor: EditorSession;
  root: string;
  tree: GitWorktree;
  reload: () => void;
}) {
  const remove = useAction(
    `git.history.worktree.remove.${tree.path}.${useId()}`,
    `Remove Worktree ${tree.path}`,
    "Git",
    useCallback(async () => {
      const answer = await confirm({
        title: `Remove the worktree ${tree.branch ?? tree.head.slice(0, 8)}?`,
        body: `This deletes ${tree.path}. Its branch is kept. Only worktrees this app created can be removed here.`,
        cancelId: "cancel",
        actions: [
          { id: "remove", label: "Remove Worktree", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
      });
      if (answer !== "remove") return;
      await editor.connection.call("git.worktreeRemove", {
        root,
        path: tree.path,
        confirm: true,
      });
      showToast(`Removed worktree ${tree.path}`);
      reload();
    }, [editor, root, tree, reload]),
    tree.isMain,
  );
  return (
    <li className={styles.row}>
      <span className={styles.grow} title={tree.path}>
        {tree.branch ?? `detached at ${tree.head.slice(0, 8)}`}
        <small className={styles.muted}> {tree.path}</small>
        {tree.isMain && <small className={styles.muted}> (main)</small>}
        {tree.locked && <small className={styles.muted}> (locked)</small>}
      </span>
      {!tree.isMain && (
        <Button size="sm" onClick={remove}>
          Remove…
        </Button>
      )}
    </li>
  );
}

function Worktrees({ editor, root }: { editor: EditorSession; root: string }) {
  const [trees, setTrees] = useState<GitWorktree[] | string>();
  const [generation, setGeneration] = useState(0);
  useEffect(() => {
    let live = true;
    editor.connection
      .call("git.worktrees", { root })
      .then(({ worktrees }) => live && setTrees(worktrees))
      .catch(
        (error: unknown) => live && setTrees(HostError.from(error).message),
      );
    return () => {
      live = false;
    };
  }, [editor, root, generation]);
  const reload = useCallback(() => setGeneration((value) => value + 1), []);
  return (
    <section className={styles.panel} aria-label="Worktrees">
      <h3>Worktrees</h3>
      {trees === undefined ? null : typeof trees === "string" ? (
        <p className={styles.muted} role="alert">
          {trees}
        </p>
      ) : (
        <ul className={styles.files}>
          {trees.map((tree) => (
            <WorktreeRow
              key={tree.path}
              editor={editor}
              root={root}
              tree={tree}
              reload={reload}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

/** Commit history of the workspace repository, or of one file (`path`), with commit detail,
 * merge preview and worktrees. Pages of 100 commits. */
export function GitHistory({
  editor,
  path,
}: {
  editor: EditorSession;
  path: string;
}) {
  const root = editor.workspace.rootPath;
  const [limit, setLimit] = useState(PAGE);
  const [commits, setCommits] = useState<GitCommit[]>([]);
  const [error, setError] = useState("");
  const [loaded, setLoaded] = useState(false);
  const [active, setActive] = useState(-1);
  useEffect(() => {
    let live = true;
    editor.connection
      .call("git.log", { root, limit, path: path || undefined })
      .then(({ commits }) => {
        if (!live) return;
        setCommits(commits);
        setError("");
        setLoaded(true);
      })
      .catch((error: unknown) => {
        if (live) setError(HostError.from(error).message);
      });
    return () => {
      live = false;
    };
  }, [editor, root, path, limit]);
  const hasMore = commits.length === limit;
  const more = useAction(
    "git.history.more." + useId(),
    "Load Older Commits",
    "Git",
    useCallback(() => setLimit((value) => value + PAGE), []),
    !hasMore,
  );
  const selected = active >= 0 ? commits[active] : undefined;
  return (
    <section className={styles.history} aria-label="Git History">
      <h2>{path ? `History of ${path}` : "Git History"}</h2>
      {error && (
        <p className={styles.muted} role="alert">
          {error}
        </p>
      )}
      {loaded && !commits.length && <p className={styles.muted}>No commits.</p>}
      <VirtualList
        items={commits}
        active={active}
        rowHeight={44}
        label="Commits"
        itemId={(index) => `git-commit-${index}`}
        onKeyDown={(event) => {
          const step =
            event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
          if (!step) return;
          event.preventDefault();
          const next = active + step;
          if (next >= 0 && next < commits.length) setActive(next);
        }}
        render={(commit, index) => (
          <button
            type="button"
            role="treeitem"
            aria-selected={active === index}
            id={`git-commit-${index}`}
            tabIndex={-1}
            className={styles.commit}
            onClick={() => setActive(index)}
          >
            <strong>{commit.subject}</strong>
            <small>
              {commit.shortSha} · {commit.author} ·{" "}
              {new Date(commit.date).toLocaleDateString()}
            </small>
          </button>
        )}
      />
      {hasMore && (
        <Button size="sm" onClick={more}>
          Load Older Commits
        </Button>
      )}
      {selected && (
        <CommitDetail
          key={selected.sha}
          editor={editor}
          root={root}
          commit={selected}
        />
      )}
      {!path && <MergePreview editor={editor} root={root} />}
      {!path && <Worktrees editor={editor} root={root} />}
    </section>
  );
}
