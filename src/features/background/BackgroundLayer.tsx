import type { HostConnection } from "../../host/connection";
import { useSetting } from "../settings/settingsStore";
import { ParticleCanvas } from "./animations/ParticleCanvas";
import { WallpaperLayer } from "./WallpaperLayer";
import styles from "./background.module.css";

export function BackgroundLayer({ host }: { host: HostConnection }) {
  const wallpaper = useSetting("background.wallpaper");
  const animation = useSetting("background.animation");
  return (
    <div className={styles.layer} aria-hidden="true">
      {wallpaper && <WallpaperLayer host={host} selected={wallpaper} />}
      {animation !== "none" && <ParticleCanvas animation={animation} />}
    </div>
  );
}
