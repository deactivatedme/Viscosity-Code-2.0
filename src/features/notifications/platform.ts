import {
  isPermissionGranted,
  onAction,
  requestPermission,
  sendNotification,
} from "@tauri-apps/plugin-notification";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { HostConnection } from "../../host/connection";
import type { NoticeTarget } from "./model";
import { showError } from "../../shell/toasts";

export async function permission(
  kind: HostConnection["kind"],
  request = false,
) {
  if (kind === "tauri")
    return (
      (await isPermissionGranted()) ||
      (request && (await requestPermission()) === "granted")
    );
  if (typeof Notification === "undefined") return false;
  return (
    Notification.permission === "granted" ||
    (request && (await Notification.requestPermission()) === "granted")
  );
}

function target(
  extra: Record<string, unknown> | undefined,
): NoticeTarget | undefined {
  if (
    extra &&
    (extra.kind === "session" || extra.kind === "mission") &&
    typeof extra.id === "string" &&
    typeof extra.workspaceId === "string"
  )
    return { kind: extra.kind, id: extra.id, workspaceId: extra.workspaceId };
}

export async function listenForNoticeClicks(
  kind: HostConnection["kind"],
  open: (target: NoticeTarget) => void,
) {
  if (kind !== "tauri") return () => {};
  const listener = await onAction((event) => {
    const payload = target(event.notification?.extra);
    if (payload) {
      void getCurrentWindow().setFocus().catch(showError);
      open(payload);
    }
  });
  return () => {
    void listener.unregister().catch(showError);
  };
}

export function notify(
  kind: HostConnection["kind"],
  title: string,
  body: string,
  target: NoticeTarget,
  open: (target: NoticeTarget) => void,
) {
  if (kind === "tauri") {
    sendNotification({ title, body, extra: { ...target } });
  } else {
    const alert = new Notification(title, { body });
    alert.onclick = () => {
      window.focus();
      open(target);
      alert.close();
    };
  }
}

export async function chime() {
  if (typeof AudioContext === "undefined") return;
  const audio = new AudioContext();
  await audio.resume();
  const now = audio.currentTime;
  for (const [index, pitch] of [440, 659.25].entries()) {
    const start = now + index * 0.12,
      oscillator = audio.createOscillator(),
      gain = audio.createGain();
    oscillator.type = "sine";
    oscillator.frequency.value = pitch;
    gain.gain.setValueAtTime(0.06, start);
    gain.gain.exponentialRampToValueAtTime(0.001, start + 0.16);
    oscillator.connect(gain).connect(audio.destination);
    oscillator.start(start);
    oscillator.stop(start + 0.18);
    if (index === 1)
      oscillator.onended = () => {
        void audio.close();
      };
  }
}
