// Small dots on explorer rows for files other participants have open.
import { useMemo } from "react";
import { useShallow } from "zustand/react/shallow";
import type { ShareParticipant } from "../../protocol/generated/ShareParticipant";
import { codeshareStore } from "./store";
import styles from "./codeshare.module.css";

export function useOpenByOthers() {
  const participants = codeshareStore(
    useShallow((state) =>
      state.role
        ? state.participants.filter(
            (item) =>
              item.connected && item.openFile && item.id !== state.me?.id,
          )
        : [],
    ),
  );
  return useMemo(() => {
    const map = new Map<string, ShareParticipant[]>();
    for (const item of participants) {
      if (!item.openFile) continue;
      map.set(item.openFile, [...(map.get(item.openFile) ?? []), item]);
    }
    return map;
  }, [participants]);
}

export function OpenByOthers({
  participants,
}: {
  participants: ShareParticipant[];
}) {
  const names = participants.map((item) => item.name).join(", ");
  return (
    <span
      className={styles.dots}
      role="img"
      aria-label={`Open by ${names}`}
      data-tooltip={`Open by ${names}`}
    >
      {participants.slice(0, 3).map((item) => (
        <span
          key={item.id}
          className={`${styles.dot} ${styles[`colour${Math.min(4, Math.max(1, item.colour))}`]}`}
        />
      ))}
    </span>
  );
}
