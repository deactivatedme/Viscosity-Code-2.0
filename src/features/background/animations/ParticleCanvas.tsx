import { useEffect, useRef } from "react";
import { getTheme, subscribeTheme } from "../../../design/theme";
import { useSetting } from "../../settings/settingsStore";
import { animationEnabled, reducedMotionQuery } from "../motion";
import { petalTints } from "../colors";
import { create as petals } from "./petals";
import { create as stars } from "./stars";
import type { Simulation } from "./simulation";
import styles from "../background.module.css";

export function ParticleCanvas({
  animation,
}: {
  animation: "petals" | "stars";
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const density = useSetting("background.animationDensity");
  const speed = useSetting("background.animationSpeed");
  const color = useSetting("background.animationColor");
  const motion = useSetting("appearance.motion");

  useEffect(() => {
    const target = canvas.current;
    const context = target?.getContext("2d", { alpha: true });
    if (!target || !context) return;
    const node = target;
    const ctx = context;
    const reduced = matchMedia(reducedMotionQuery);
    const allowed = () => animationEnabled(motion, reduced.matches);
    const interval = 1000 / 30;
    let frame = 0;
    let last = 0;
    let due = 0;
    let width = 0;
    let height = 0;
    let simulation: Simulation;

    function render(now: number) {
      if (!allowed() || document.hidden) {
        frame = 0;
        return;
      }
      frame = requestAnimationFrame(render);
      if (now + 0.5 < due) return;
      simulation.step(last ? Math.min(100, now - last) : 0);
      last = now;
      due = (due && now - due < interval ? due : now) + interval;
      ctx.clearRect(0, 0, width, height);
      simulation.draw(ctx);
    }

    function resume() {
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
      last = due = 0;
      if (!allowed()) ctx.clearRect(0, 0, width, height);
      else if (!document.hidden) frame = requestAnimationFrame(render);
    }

    function reset() {
      width = window.innerWidth;
      height = window.innerHeight;
      const ratio = Math.min(window.devicePixelRatio || 1, 2);
      node.width = Math.round(width * ratio);
      node.height = Math.round(height * ratio);
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
      const theme = getTheme();
      const colors =
        animation === "petals"
          ? petalTints(
              color || theme?.colors.accent || "#fff",
              theme?.type === "light",
            )
          : [theme?.colors["fg-1"] || "#fff"];
      const create = animation === "petals" ? petals : stars;
      simulation = create({
        width,
        height,
        density,
        speed,
        colors,
        rng: Math.random,
      });
      resume();
    }

    reset();
    const unsubscribe = subscribeTheme(reset);
    window.addEventListener("resize", reset);
    document.addEventListener("visibilitychange", resume);
    reduced.addEventListener("change", resume);
    return () => {
      unsubscribe();
      window.removeEventListener("resize", reset);
      document.removeEventListener("visibilitychange", resume);
      reduced.removeEventListener("change", resume);
      cancelAnimationFrame(frame);
      node.width = 0;
      node.height = 0;
    };
  }, [animation, color, density, speed, motion]);

  return (
    <canvas ref={canvas} data-animation={animation} className={styles.canvas} />
  );
}
