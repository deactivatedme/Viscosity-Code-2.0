import type { SettingValue } from "../settings/registry";

export const reducedMotionQuery = "(prefers-reduced-motion: reduce)";

export function animationEnabled(
  motion: SettingValue<"appearance.motion">,
  reduced: boolean,
) {
  return motion === "on" || (motion === "system" && !reduced);
}

export function reducedMotion() {
  return matchMedia(reducedMotionQuery).matches;
}

export function subscribeReducedMotion(listener: () => void) {
  const media = matchMedia(reducedMotionQuery);
  media.addEventListener("change", listener);
  return () => media.removeEventListener("change", listener);
}
