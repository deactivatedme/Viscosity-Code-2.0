import {
  contributed,
  contributionId,
  extensions,
} from "../extensions/contributions";
import { useState } from "react";
import { Button } from "../../design/primitives/controls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import { showError } from "../../shell/toasts";
import type { Scope } from "../settings/settingsStore";
import { getSetting, setSetting, useSetting } from "../settings/settingsStore";
import { customVoices, parseVoice, voiceLibrary } from "../voice/strings";
import type { Voice } from "../voice/strings";
import { saveCustom } from "./library";
import { ShareButton } from "./ShareButton";
import styles from "./share.module.css";

export function VoiceSettings({ scope }: { scope: Scope }) {
  const stored = useSetting("appearance.customVoices");
  const active = useSetting("appearance.voice");
  const custom = customVoices(stored);
  const extra = contributed(
    extensions((state) => state.manifests),
    "voices",
  );
  const attribution = new Map(
    extra
      .filter(
        ({ item }) => !custom.some(({ id }) => id === contributionId(item)),
      )
      .map(({ extension, item }) => [contributionId(item), extension.name]),
  );
  const voices = voiceLibrary([...stored, ...extra.map(({ item }) => item)]);
  const [draft, setDraft] = useState<string>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  async function save() {
    if (!draft) return;
    setBusy(true);
    setError("");
    try {
      if (new TextEncoder().encode(draft).length > 64 * 1024)
        throw Error("A custom voice must be 64 KiB or smaller.");
      const saved = await saveCustom(parseVoice(JSON.parse(draft)), "replace");
      if (saved) setDraft(undefined);
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }
  async function remove(voice: Voice) {
    if (
      (await confirm({
        title: `Delete ${voice.name}?`,
        body: null,
        cancelId: "cancel",
        actions: [
          { id: "delete", label: "Delete", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
      })) !== "delete"
    )
      return;
    if (getSetting("appearance.voice") === voice.id)
      await setSetting("appearance.voice", "default", scope);
    await setSetting(
      "appearance.customVoices",
      custom.filter(({ id }) => id !== voice.id).map((entry) => ({ ...entry })),
    );
  }
  return (
    <section className={styles.section} aria-label="Voices">
      <h2>Voices</h2>
      <Button
        onClick={() => {
          const current = voices.find(({ id }) => id === active) ?? voices[0];
          setError("");
          setDraft(
            JSON.stringify(
              { ...current, id: "my-voice", name: "My Voice" },
              null,
              2,
            ),
          );
        }}
      >
        New Voice from Current…
      </Button>
      {voices.map((voice) => (
        <div key={voice.id} className={styles.actions}>
          <strong>
            {voice.name}
            {attribution.has(voice.id) && (
              <small> · {attribution.get(voice.id)}</small>
            )}
          </strong>
          <Button
            size="sm"
            disabled={active === voice.id}
            onClick={() =>
              void setSetting("appearance.voice", voice.id, scope).catch(
                showError,
              )
            }
          >
            {active === voice.id ? "Active" : "Activate"}
          </Button>
          <ShareButton
            item={() => ({ kind: "voice", name: voice.name, data: voice })}
          />
          {custom.some(({ id }) => id === voice.id) && (
            <Button
              size="sm"
              onClick={() => void remove(voice).catch(showError)}
            >
              Delete {voice.name}
            </Button>
          )}
        </div>
      ))}
      {draft !== undefined && (
        <ModalFrame
          label="New Voice"
          cancel={() => {
            if (!busy) setDraft(undefined);
          }}
        >
          <form
            className={styles.form}
            onSubmit={(event) => {
              event.preventDefault();
              if (!busy) void save();
            }}
          >
            <h2>New Voice</h2>
            <textarea
              rows={12}
              aria-label="Voice JSON"
              value={draft}
              onChange={(event) => setDraft(event.target.value)}
            />
            {error && (
              <p role="alert" className={styles.error}>
                {error}
              </p>
            )}
            <div className={styles.actions}>
              <Button onClick={() => setDraft(undefined)}>Cancel</Button>
              <Button type="submit" variant="primary" disabled={busy}>
                Save Voice
              </Button>
            </div>
          </form>
        </ModalFrame>
      )}
    </section>
  );
}
