import { useEffect, useMemo, useState } from "react";
import type { CSSProperties } from "react";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import { showError } from "../../shell/toasts";
import { useSetting } from "../settings/settingsStore";
import { loadWallpaper } from "./wallpapers";
import type { WallpaperLease } from "./wallpapers";
import styles from "./background.module.css";

interface Frame extends WallpaperLease {
  key: number;
  ref: string;
}

function fadeTime() {
  const rule = getComputedStyle(document.documentElement)
    .getPropertyValue("--vc-motion-base")
    .trim();
  const value = Number.parseFloat(rule);
  return Math.max(
    0,
    Number.isFinite(value) ? value * (rule.endsWith("ms") ? 4 : 4000) : 0,
  );
}

export function WallpaperLayer({
  host,
  selected,
}: {
  host: HostConnection;
  selected: string;
}) {
  const playlist = useSetting("background.slideshow");
  const minutes = useSetting("background.slideshowMinutes");
  const opacity = useSetting("background.wallpaperOpacity");
  const fit = useSetting("background.wallpaperFit");
  const position = useSetting("background.wallpaperPosition");
  const offset = useSetting("background.wallpaperOffsetX");
  const blur = useSetting("background.wallpaperBlur");
  const slideshow = selected === "slideshow";
  const refs = useMemo(
    () => (slideshow ? playlist : selected ? [selected] : []),
    [selected, slideshow, playlist],
  );
  const [frames, setFrames] = useState<Frame[]>([]);

  useEffect(() => {
    let live = true;
    let loading = false;
    let key = 0;
    let index = 0;
    let current: Frame | undefined;
    let previous: Frame | undefined;
    let fadeTimer: ReturnType<typeof setTimeout> | undefined;
    setFrames([]);

    async function advance() {
      if (loading || !refs.length) return;
      loading = true;
      try {
        for (let checked = 0; checked < refs.length; checked++) {
          const ref = refs[index % refs.length];
          index++;
          if (ref === current?.ref) continue;
          let lease: WallpaperLease | undefined;
          try {
            lease = await loadWallpaper(host, ref);
          } catch (error) {
            if (HostError.from(error).code !== "not_found") showError(error);
          }
          if (!live) {
            lease?.release();
            return;
          }
          if (!lease) continue;
          clearTimeout(fadeTimer);
          previous?.release();
          previous = current;
          current = { ...lease, ref, key: ++key };
          setFrames(previous ? [previous, current] : [current]);
          if (previous) {
            fadeTimer = setTimeout(() => {
              previous?.release();
              previous = undefined;
              if (current) setFrames([current]);
            }, fadeTime() + 32);
          }
          return;
        }
      } finally {
        loading = false;
      }
    }

    void advance();
    const timer =
      slideshow && refs.length > 1
        ? setInterval(() => void advance(), minutes * 60_000)
        : undefined;
    return () => {
      live = false;
      clearInterval(timer);
      clearTimeout(fadeTimer);
      previous?.release();
      current?.release();
    };
  }, [host, refs, slideshow, minutes]);

  return frames.map((frame, index) => (
    <img
      key={frame.key}
      src={frame.url}
      alt=""
      data-wallpaper={frame.ref}
      className={`${styles.wallpaper} ${slideshow ? (index === frames.length - 1 ? styles.fadeIn : styles.fadeOut) : ""}`}
      style={
        {
          objectFit: fit,
          transform: offset ? `translateX(${offset}vw)` : undefined,
          maskImage: offset
            ? `linear-gradient(to ${offset > 0 ? "right" : "left"}, transparent, black 25%)`
            : undefined,
          objectPosition: `${position} center`,
          filter: blur ? `blur(${blur}px)` : undefined,
          "--wallpaper-opacity": opacity / 100,
        } as CSSProperties
      }
    />
  ));
}
