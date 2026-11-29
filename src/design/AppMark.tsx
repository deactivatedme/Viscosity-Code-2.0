export const markViewBox = "100 84 312 392";
export const markStroke = "M150 132 L256 318 L362 132";
export const markDrop =
  "M256 366 C256 366 224 404 224 424 A32 32 0 0 0 288 424 C288 404 256 366 256 366 Z";

export function AppMark({
  size,
  tile = false,
}: {
  size: number;
  tile?: boolean;
}) {
  return tile ? (
    <img alt="" src="/logo.svg" width={size} height={size} />
  ) : (
    <svg
      aria-hidden="true"
      width={size}
      height={size}
      viewBox={markViewBox}
      style={{ color: "var(--vc-accent)", flexShrink: 0 }}
    >
      <path
        d={markStroke}
        fill="none"
        stroke="currentColor"
        strokeWidth="70"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path d={markDrop} fill="currentColor" />
    </svg>
  );
}
