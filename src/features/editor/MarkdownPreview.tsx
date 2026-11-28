import type { HostConnection } from "../../host/connection";
import { openWebUrl } from "./openWebUrl";
import {
  isValidElement,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { getTheme, subscribeTheme } from "../../design/theme";
import type { ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import type { Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { showError } from "../../shell/toasts";
import { loadMonaco } from "./documents";
import type { ReadyDocument } from "./documents";
import type { EditorSession } from "./EditorSession";
import { MarkdownImage } from "./ImagePreview";
import { classifyLink } from "./links";
import styles from "./preview.module.css";

function HighlightedCode({
  code,
  language,
}: {
  code: string;
  language: string;
}) {
  const theme = useSyncExternalStore(subscribeTheme, getTheme);
  const [highlight, setHighlight] = useState<{
    code: string;
    language: string;
    html: string;
    theme: typeof theme;
  }>();
  useEffect(() => {
    let live = true;
    void loadMonaco()
      .then(async (monaco) => {
        if (!live) return;
        if (theme) monaco.editor.setTheme("viscosity");
        const mode = monaco.languages
          .getLanguages()
          .find(
            ({ id, aliases }) =>
              id === language ||
              aliases?.some((alias) => alias.toLowerCase() === language),
          );
        if (!mode) return;
        const html = await monaco.editor.colorize(code, mode.id, {});
        if (live) setHighlight({ code, language, html, theme });
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [code, language, theme]);
  if (
    highlight?.code === code &&
    highlight.language === language &&
    highlight.theme === theme
  ) {
    return (
      <code
        data-highlighted
        dangerouslySetInnerHTML={{ __html: highlight.html }}
      />
    );
  }
  return <code>{code}</code>;
}

export async function copyMarkdownText(text: string) {
  if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
  await navigator.clipboard.writeText(text);
}

function asText(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(asText).join("");
  if (node && typeof node === "object" && "props" in node) {
    const props = node.props as { children?: ReactNode } | null;
    return asText(props?.children);
  }
  return "";
}

function headingId(children: ReactNode) {
  return asText(children)
    .toLowerCase()
    .trim()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s+/g, "-");
}

export function MarkdownPreview({
  session,
  group,
  doc,
}: {
  session: EditorSession;
  group: string;
  doc: ReadyDocument;
}) {
  const [content, setContent] = useState(() => doc.model.getValue());
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    const model = doc.model;
    setContent(model.getValue());
    const subscription = model.onDidChangeContent(() => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (!model.isDisposed()) setContent(model.getValue());
      }, 100);
    });
    return () => {
      clearTimeout(timer);
      subscription.dispose();
    };
  }, [doc.model]);

  return (
    <div className={styles.markdownScroller}>
      <MarkdownContent
        host={session.connection}
        root={session.workspace.rootPath}
        path={doc.path}
        content={content}
        open={(path) => session.open(path, group)}
        label="Markdown preview"
      />
    </div>
  );
}

export function MarkdownContent({
  host,
  root,
  path,
  content,
  open,
  label,
  copyCode = false,
}: {
  host: HostConnection;
  root: string;
  path: string;
  content: string;
  label: string;
  open(path: string): void;
  copyCode?: boolean;
}) {
  const article = useRef<HTMLElement>(null);
  const components = useMemo<Components>(() => {
    const title =
      (Tag: "h1" | "h2" | "h3" | "h4" | "h5" | "h6") =>
      ({ children }: { children?: ReactNode }) => (
        <Tag id={headingId(children)}>{children}</Tag>
      );
    return {
      h1: title("h1"),
      h2: title("h2"),
      h3: title("h3"),
      h4: title("h4"),
      h5: title("h5"),
      h6: title("h6"),
      pre: ({ children }) =>
        copyCode ? (
          <div className={styles.copyBlock}>
            <div className={styles.codeHeader}>
              <span>
                {isValidElement<{ className?: string }>(children)
                  ? (children.props.className?.match(
                      /language-([^\s]+)/,
                    )?.[1] ?? "Text")
                  : "Text"}
              </span>
              <button
                type="button"
                onClick={() =>
                  void copyMarkdownText(asText(children)).catch(showError)
                }
              >
                Copy code
              </button>
            </div>
            <pre>{children}</pre>
          </div>
        ) : (
          <pre>{children}</pre>
        ),
      code: ({ className, children }) => {
        const language = /(?:^|\s)language-([^\s]+)/
          .exec(className ?? "")?.[1]
          ?.toLowerCase();
        return language ? (
          <HighlightedCode
            code={asText(children).replace(/\n$/, "")}
            language={language}
          />
        ) : (
          <code>{children}</code>
        );
      },
      a: ({ href, children }) => {
        const link = classifyLink(href ?? "", root, path);
        const safe =
          link.kind === "external"
            ? link.url
            : link.kind === "fragment"
              ? `#${encodeURIComponent(link.fragment)}`
              : "#";
        return (
          <a
            href={safe}
            onClick={(event) => {
              event.preventDefault();
              switch (link.kind) {
                case "fragment":
                  article.current
                    ?.querySelector(`[id="${CSS.escape(link.fragment)}"]`)
                    ?.scrollIntoView();
                  break;
                case "file":
                  open(link.path);
                  break;
                case "external":
                  void openWebUrl(host, link.url).catch(showError);
                  break;
                case "blocked":
                  showError(new Error(`Blocked link: ${link.scheme}`));
                  break;
              }
            }}
          >
            {children}
          </a>
        );
      },
      img: ({ src, alt }) => {
        const link = classifyLink(
          typeof src === "string" ? src : "",
          root,
          path,
        );
        if (link.kind === "external")
          return (
            <span className={styles.muted}>
              {alt} (remote image not loaded)
            </span>
          );
        if (link.kind !== "file")
          return <span className={styles.muted}>{alt}</span>;
        return <MarkdownImage host={host} path={link.path} alt={alt ?? ""} />;
      },
      input: ({ checked }) => (
        <input type="checkbox" disabled readOnly checked={checked} />
      ),
    };
  }, [host, root, path, open, copyCode]);

  return (
    <article ref={article} className={styles.markdown} aria-label={label}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        skipHtml
        urlTransform={(url) => url}
        components={components}
      >
        {content}
      </ReactMarkdown>
    </article>
  );
}
