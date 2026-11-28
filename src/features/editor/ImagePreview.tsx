import { useEffect, useState } from "react";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import { decodeBytes } from "../terminal/output";
import { editorStore } from "./documents";
import { imageMime } from "./tabs";
import styles from "./preview.module.css";

type ImageData =
  | { path: string; url: string; size: number }
  | { path: string; error: HostError };

export function useImage(host: HostConnection, path: string) {
  const [data, setData] = useState<ImageData>();
  useEffect(() => {
    let live = true;
    let objectUrl: string | undefined;
    void host
      .call("fs.readBinary", { path, maxBytes: 64 * 1024 * 1024 })
      .then(({ dataBase64, size }) => {
        if (!live) return;
        const bytes = Uint8Array.from(decodeBytes(dataBase64));
        objectUrl = URL.createObjectURL(
          new Blob([bytes], {
            type: imageMime(path) ?? "application/octet-stream",
          }),
        );
        setData({ path, url: objectUrl, size });
      })
      .catch((error: unknown) => {
        if (live) setData({ path, error: HostError.from(error) });
      });
    return () => {
      live = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [host, path]);
  return data?.path === path ? data : undefined;
}

export function ImagePreview({
  host,
  path,
  label,
}: {
  host: HostConnection;
  path: string;
  label: string;
}) {
  const data = useImage(host, path);
  const [actual, setActual] = useState(false);
  const [invalid, setInvalid] = useState(false);
  if (!data) return null;
  if ("error" in data || invalid) {
    const message =
      "error" in data
        ? data.error.code === "too_large"
          ? "This image is too large to open here."
          : data.error.message
        : "The image could not be decoded.";
    return <div className={styles.imageError}>{message}</div>;
  }
  return (
    <div className={styles.imagePane} data-actual={actual}>
      <button
        type="button"
        className={styles.imageButton}
        aria-label={actual ? "Fit image to pane" : "Show image at 100%"}
        onClick={() => setActual((previous) => !previous)}
      >
        <img
          src={data.url}
          alt={label}
          onError={() => setInvalid(true)}
          onLoad={(event) => {
            const { naturalWidth: width, naturalHeight: height } =
              event.currentTarget;
            editorStore.setState(({ images }) => ({
              images: new Map(images).set(path, {
                width,
                height,
                size: data.size,
              }),
            }));
          }}
        />
      </button>
    </div>
  );
}

export function MarkdownImage({
  host,
  path,
  alt,
}: {
  host: HostConnection;
  path: string;
  alt: string;
}) {
  const image = useImage(host, path);
  return image && "url" in image ? (
    <img className={styles.markdownImage} src={image.url} alt={alt} />
  ) : (
    <span className={styles.muted}>
      {alt}
      {image && "error" in image ? " (image not loaded)" : ""}
    </span>
  );
}
