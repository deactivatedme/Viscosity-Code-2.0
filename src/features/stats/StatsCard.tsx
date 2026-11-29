import { markPaths, markStrokeWidth } from "../../design/AppMark";
import { useAction } from "../../shell/useAction";
import { useEffect, useRef, useState } from "react";
import { Button } from "../../design/primitives/controls";
import { getTheme, subscribeTheme } from "../../design/theme";
import type { HostConnection } from "../../host/connection";
import type { UsageSummary } from "../../protocol/generated/UsageSummary";
import type { UsageDay } from "../../protocol/generated/UsageDay";
import type { Mission } from "../../protocol/generated/Mission";
import type { Workspace } from "../../protocol/generated/Workspace";
import { showToast } from "../../shell/toasts";
import { writeArtifact } from "../exports/workspaceFile";
import { activityLevels, statsMetrics } from "./model";
import styles from "./stats.module.css";

type Data = {
  summary: UsageSummary;
  days: UsageDay[];
  sessions?: number;
  missions?: Mission[];
};
function draw(canvas: HTMLCanvasElement, data: Data) {
  const ctx = canvas.getContext("2d");
  const theme = getTheme();
  if (!ctx || !theme) return;
  const { colors } = theme;
  const card = statsMetrics(
    data.summary,
    data.days,
    data.sessions,
    data.missions,
  );
  ctx.fillStyle = colors["bg-0"];
  ctx.fillRect(0, 0, 1200, 630);
  ctx.fillStyle = colors["fg-0"];
  if (!card) {
    ctx.font = "32px system-ui";
    ctx.textAlign = "center";
    ctx.fillText("No activity recorded yet", 600, 320);
    ctx.textAlign = "left";
    return;
  }
  const line = (
    text: string,
    x: number,
    y: number,
    font: string,
    color: string,
  ) => {
    ctx.fillStyle = color;
    ctx.font = font;
    ctx.fillText(text, x, y);
  };
  ctx.fillStyle = colors.accent;
  ctx.save();
  ctx.translate(78, 60);
  ctx.scale(0.16, 0.16);
  ctx.translate(-92, -108);
  ctx.strokeStyle = colors.accent;
  ctx.fillStyle = colors.accent;
  ctx.lineWidth = markStrokeWidth;
  ctx.lineJoin = "round";
  for (const { d, opacity } of markPaths) {
    const path = new Path2D(d);
    ctx.globalAlpha = opacity;
    ctx.fill(path);
    ctx.stroke(path);
  }
  ctx.restore();
  line("Viscosity Code", 146, 112, "600 54px system-ui", colors["fg-0"]);
  if (card.first && card.today)
    line(
      `${card.first} → ${card.today}`,
      80,
      160,
      "22px system-ui",
      colors["fg-2"],
    );
  card.metrics.forEach(({ label, value }, index) => {
    const x = 80 + (index % 3) * 353,
      y = 258 + Math.floor(index / 3) * 112;
    line(
      value.toLocaleString("en-US"),
      x,
      y,
      "600 44px system-ui",
      colors["fg-0"],
    );
    line(label, x, y + 37, "17px system-ui", colors["fg-2"]);
  });
  if (card.top)
    line(
      `Top agent · ${card.top}`,
      80,
      474,
      "600 22px system-ui",
      colors.accent,
    );
  const levels = activityLevels(
    data.days.map((day) =>
      day.perAdapter.reduce((sum, entry) => sum + entry.turns, 0),
    ),
  );
  const palette = [
    colors["bg-2"],
    colors["bg-4"],
    colors.info,
    colors.ok,
    colors.accent,
  ];
  for (const [index, level] of levels.entries()) {
    ctx.fillStyle = palette[level];
    ctx.fillRect(80 + index * 11.55, 510, 9, 35);
  }
  line(
    "90-day activity · turns per day",
    80,
    587,
    "20px system-ui",
    colors["fg-2"],
  );
}

export function StatsCard({
  host,
  workspace,
}: {
  host: HostConnection;
  workspace?: Workspace | null;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [data, setData] = useState<Data>();
  const [error, setError] = useState("");
  const id = workspace?.id;
  useEffect(() => {
    let active = true;
    void Promise.all([
      host.call("usage.summary", { range: "all" }),
      host.call("usage.daily", { days: 90 }),
      id ? host.call("agents.listSessions", { workspaceId: id }) : undefined,
      id ? host.call("missions.list", { workspaceId: id }) : undefined,
    ])
      .then(([summary, { days }, agents, missions]) => {
        if (active)
          setData({
            summary,
            days,
            sessions: agents?.sessions.length,
            missions: missions?.missions,
          });
      })
      .catch((error: unknown) => {
        if (active)
          setError(error instanceof Error ? error.message : String(error));
      });
    return () => {
      active = false;
    };
  }, [host, id]);

  useEffect(() => {
    if (!data) return;
    const paint = () => {
      if (canvas.current) draw(canvas.current, data);
    };
    paint();
    const unsubscribe = subscribeTheme(paint);
    return () => {
      unsubscribe();
    };
  }, [data]);

  async function image() {
    const node = canvas.current;
    if (!node) throw Error("Card is unavailable");
    return new Promise<Blob>((resolve, reject) =>
      node.toBlob(
        (blob) => (blob ? resolve(blob) : reject(Error("PNG export failed"))),
        "image/png",
      ),
    );
  }
  async function save() {
    if (!workspace) return;
    const path = await writeArtifact(
      host,
      workspace.rootPath,
      "viscosity-card.png",
      new Uint8Array(await (await image()).arrayBuffer()),
    );
    if (path) showToast(`Saved ${path}`);
  }
  async function copy() {
    await navigator.clipboard.write([
      new ClipboardItem({ "image/png": await image() }),
    ]);
    showToast("PNG copied");
  }
  const savePng = useAction(
    "stats.savePng",
    "Save PNG to Workspace",
    "Stats",
    save,
    !workspace || !data,
  );
  const copyPng = useAction("stats.copyPng", "Copy PNG", "Stats", copy, !data);
  return (
    <section className={styles.card} aria-label="My Viscosity Card">
      <header>
        <h1>My Viscosity Card</h1>
        <div>
          <Button disabled={!workspace || !data} onClick={savePng}>
            Save PNG to Workspace
          </Button>
          <Button disabled={!data} onClick={copyPng}>
            Copy PNG
          </Button>
        </div>
      </header>
      {error && <p role="alert">{error}</p>}
      {data && (
        <canvas
          ref={canvas}
          width={1200}
          height={630}
          aria-label={
            data.summary.totals.turns
              ? "Viscosity Code activity card"
              : "No activity recorded yet"
          }
        />
      )}
    </section>
  );
}
