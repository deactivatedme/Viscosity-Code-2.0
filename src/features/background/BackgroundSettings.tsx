import { ImagePlus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import {
  Button,
  IconButton,
  TextInput,
} from "../../design/primitives/controls";
import { confirm } from "../../design/primitives/Dialog";
import {
  NumberInput,
  Select,
  sentenceCase,
  Switch,
} from "../../design/primitives/settingsControls";
import { Slider } from "../../design/primitives/Slider";
import type { HostConnection } from "../../host/connection";
import { HostError } from "../../host/connection";
import type { BackgroundItem } from "../../protocol/generated/BackgroundItem";
import { showError } from "../../shell/toasts";
import { validSetting } from "../settings/registry";
import {
  getSetting,
  setSetting,
  settingsStore,
  useSetting,
} from "../settings/settingsStore";
import {
  builtinWallpaperKeys,
  fileAsBase64,
  loadWallpaper,
} from "./wallpapers";
import type { WallpaperLease } from "./wallpapers";
import styles from "./background.module.css";
import { reducedMotion, subscribeReducedMotion } from "./motion";

function Thumbnail({
  host,
  refName,
}: {
  host: HostConnection;
  refName: string;
}) {
  const node = useRef<HTMLSpanElement>(null);
  const [url, setUrl] = useState<string>();
  useEffect(() => {
    let live = true;
    let lease: WallpaperLease | undefined;
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        observer.disconnect();
        void loadWallpaper(host, refName)
          .then((loaded) => {
            if (!live) {
              loaded?.release();
              return;
            }
            lease = loaded;
            setUrl(loaded?.url);
          })
          .catch((error: unknown) => {
            if (HostError.from(error).code !== "not_found") showError(error);
          });
      },
      { rootMargin: "160px" },
    );
    if (node.current) observer.observe(node.current);
    return () => {
      live = false;
      observer.disconnect();
      lease?.release();
    };
  }, [host, refName]);
  return (
    <span ref={node} className={styles.thumbnail}>
      {url && <img src={url} alt="" />}
    </span>
  );
}

interface Tile {
  ref: string;
  name: string;
  item?: BackgroundItem;
}

export function BackgroundSettings({ host }: { host: HostConnection }) {
  const animation = useSetting("background.animation");
  const motion = useSetting("appearance.motion");
  const systemReduced = useSyncExternalStore(
    subscribeReducedMotion,
    reducedMotion,
  );
  const density = useSetting("background.animationDensity");
  const speed = useSetting("background.animationSpeed");
  const color = useSetting("background.animationColor");
  const wallpaper = useSetting("background.wallpaper");
  const slideshow = useSetting("background.slideshow");
  const minutes = useSetting("background.slideshowMinutes");
  const opacity = useSetting("background.wallpaperOpacity");
  const fit = useSetting("background.wallpaperFit");
  const position = useSetting("background.wallpaperPosition");
  const blur = useSetting("background.wallpaperBlur");
  const offset = useSetting("background.wallpaperOffsetX");
  const surface = useSetting("background.surfaceOpacity");
  const [items, setItems] = useState<BackgroundItem[]>([]);
  const [colorError, setColorError] = useState<string>();
  const [minutesError, setMinutesError] = useState<string>();
  const input = useRef<HTMLInputElement>(null);
  const mode = wallpaper === "slideshow";
  useEffect(() => {
    let active = true;
    void host
      .call("backgrounds.list", {})
      .then(({ items }) => {
        if (active) setItems(items);
      })
      .catch(showError);
    return () => {
      active = false;
    };
  }, [host]);

  const tiles: Tile[] = [
    ...builtinWallpaperKeys.map((key) => ({
      ref: `builtin:${key}`,
      name: key,
    })),
    ...items.map((item) => ({ ref: `user:${item.id}`, name: item.name, item })),
  ];

  async function add(files: File[]) {
    for (const file of files) {
      try {
        if (file.size > 16 * 1024 * 1024)
          throw new Error("Background images must be 16 MiB or smaller");
        const item = await host.call("backgrounds.add", {
          name: file.name,
          dataBase64: await fileAsBase64(file),
        });
        setItems((previous) => [item, ...previous]);
      } catch (error) {
        showError(error);
      }
    }
  }
  async function remove(item: BackgroundItem) {
    if (
      (await confirm({
        title: `Delete ${item.name}?`,
        body: null,
        cancelId: "cancel",
        actions: [
          { id: "delete", label: "Delete", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
      })) !== "delete"
    )
      return;
    await host.call("backgrounds.remove", { id: item.id });
    setItems((previous) => previous.filter(({ id }) => id !== item.id));
    const ref = `user:${item.id}`;
    const refs = getSetting("background.slideshow");
    if (refs.includes(ref))
      await setSetting(
        "background.slideshow",
        refs.filter((item) => item !== ref),
      );
    if (getSetting("background.wallpaper") === ref)
      await setSetting("background.wallpaper", "");
  }
  function playAnyway() {
    const { workspace, workspaceScope } = settingsStore.getState();
    const scope =
      workspace["appearance.motion"] === undefined
        ? "user"
        : (workspaceScope ?? "user");
    void setSetting("appearance.motion", "on", scope).catch(showError);
  }
  function pick(ref: string) {
    void setSetting("background.wallpaper", ref).catch(showError);
  }
  function setColor(value: string) {
    if (!validSetting("background.animationColor", value)) {
      setColorError("Enter #rgb or #rrggbb, or leave it empty.");
      return;
    }
    setColorError(undefined);
    void setSetting("background.animationColor", value).catch(showError);
  }

  return (
    <div className={styles.settings}>
      <div className={styles.controls}>
        <label>
          <span>Animation</span>
          <Select
            label="Animation"
            value={animation}
            options={["none", "petals", "stars"]}
            format={sentenceCase}
            onChange={(value) =>
              void setSetting(
                "background.animation",
                value as typeof animation,
              ).catch(showError)
            }
          />
        </label>
        {animation !== "none" && motion === "system" && systemReduced && (
          <div>
            <p>Animation paused: your system asks for reduced motion</p>
            <Button size="sm" onClick={playAnyway}>
              Play anyway
            </Button>
          </div>
        )}
        <label>
          <span>Animation Density</span>
          <Select
            label="Animation Density"
            value={density}
            options={["low", "medium", "high"]}
            format={sentenceCase}
            onChange={(value) =>
              void setSetting(
                "background.animationDensity",
                value as typeof density,
              ).catch(showError)
            }
          />
        </label>
        <Slider
          label="Animation Speed"
          value={speed}
          min={0.25}
          max={3}
          step={0.05}
          unit="×"
          onChange={(next) =>
            void setSetting("background.animationSpeed", next).catch(showError)
          }
        />
        <label>
          <span>Animation Color</span>
          <TextInput
            key={color}
            aria-label="Animation Color"
            placeholder="Theme accent"
            defaultValue={color}
            onBlur={(event) => setColor(event.currentTarget.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") setColor(event.currentTarget.value);
            }}
          />
        </label>
        {colorError && (
          <span className={styles.error} role="alert">
            {colorError}
          </span>
        )}
      </div>
      <div className={styles.galleryHeader}>
        <h2>Wallpaper</h2>
        <Button size="sm" onClick={() => input.current?.click()}>
          <ImagePlus size={14} />
          Add Images…
        </Button>
        <input
          ref={input}
          type="file"
          hidden
          accept="image/png,image/jpeg,image/webp,image/gif"
          multiple
          aria-label="Add background images"
          onChange={(event) => {
            const files = Array.from(event.currentTarget.files ?? []);
            event.currentTarget.value = "";
            void add(files);
          }}
        />
      </div>
      <div className={styles.slideshow}>
        <label>
          <span>Slideshow</span>
          <Switch
            label="Slideshow"
            checked={mode}
            onChange={(next) => pick(next ? "slideshow" : "")}
          />
        </label>
        {mode && (
          <label>
            <span>Slideshow Minutes</span>
            <NumberInput
              label="Slideshow Minutes"
              min={1}
              max={240}
              value={minutes}
              onError={setMinutesError}
              onChange={(next) =>
                void setSetting("background.slideshowMinutes", next).catch(
                  showError,
                )
              }
            />
          </label>
        )}
        {minutesError && (
          <span className={styles.error} role="alert">
            {minutesError}
          </span>
        )}
      </div>
      <div className={styles.gallery}>
        <button
          type="button"
          className={styles.tile}
          aria-pressed={wallpaper === ""}
          onClick={() => pick("")}
        >
          <span className={styles.thumbnail} />
          <span>None</span>
        </button>
        {tiles.map((tile) => (
          <div className={styles.tileWrap} key={tile.ref}>
            {mode ? (
              <label
                className={styles.tile}
                data-selected={slideshow.includes(tile.ref)}
              >
                <Thumbnail host={host} refName={tile.ref} />
                <span>
                  <input
                    type="checkbox"
                    checked={slideshow.includes(tile.ref)}
                    onChange={(event) => {
                      const next = event.currentTarget.checked
                        ? [...slideshow, tile.ref]
                        : slideshow.filter((ref) => ref !== tile.ref);
                      void setSetting("background.slideshow", next).catch(
                        showError,
                      );
                    }}
                  />
                  {tile.name}
                </span>
              </label>
            ) : (
              <button
                type="button"
                className={styles.tile}
                aria-pressed={wallpaper === tile.ref}
                onClick={() => pick(tile.ref)}
              >
                <Thumbnail host={host} refName={tile.ref} />
                <span>{tile.name}</span>
              </button>
            )}
            {tile.item && (
              <IconButton
                className={styles.delete}
                size="sm"
                label={`Delete ${tile.name}`}
                onClick={() => {
                  if (tile.item) void remove(tile.item).catch(showError);
                }}
              >
                <Trash2 size={13} />
              </IconButton>
            )}
          </div>
        ))}
      </div>
      <div className={styles.controls}>
        <Slider
          label="Wallpaper Opacity"
          unit="%"
          value={opacity}
          min={10}
          max={100}
          onChange={(next) =>
            void setSetting("background.wallpaperOpacity", next).catch(
              showError,
            )
          }
        />
        <Slider
          label="Wallpaper Blur"
          unit="px"
          value={blur}
          min={0}
          max={24}
          onChange={(next) =>
            void setSetting("background.wallpaperBlur", next).catch(showError)
          }
        />
        <Slider
          label="Wallpaper Horizontal Offset"
          unit="%"
          value={offset}
          min={-50}
          max={50}
          onChange={(next) =>
            void setSetting("background.wallpaperOffsetX", next).catch(
              showError,
            )
          }
        />
        <Slider
          label="Surface Opacity"
          unit="%"
          value={surface}
          min={40}
          max={100}
          onChange={(next) =>
            void setSetting("background.surfaceOpacity", next).catch(showError)
          }
        />
        <label>
          <span>Wallpaper Fit</span>
          <Select
            label="Wallpaper Fit"
            value={fit}
            options={["cover", "contain"]}
            format={sentenceCase}
            onChange={(next) =>
              void setSetting(
                "background.wallpaperFit",
                next as typeof fit,
              ).catch(showError)
            }
          />
        </label>
        <label>
          <span>Wallpaper Position</span>
          <Select
            label="Wallpaper Position"
            value={position}
            options={["left", "center", "right"]}
            format={sentenceCase}
            onChange={(next) =>
              void setSetting(
                "background.wallpaperPosition",
                next as typeof position,
              ).catch(showError)
            }
          />
        </label>
      </div>
    </div>
  );
}
