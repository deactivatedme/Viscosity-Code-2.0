export const markViewBox = "92 108 328 304";
export const markStrokeWidth = 12;
export const markPaths = [
  { d: "M312 120 L408 120 L304 311.6 L256 223 Z", opacity: 0.55 },
  { d: "M104 120 L200 120 L304 311.6 L256 400 Z", opacity: 1 },
] as const;

/** The monochrome mark. It draws in the primary text colour of the active theme. */
export function AppMark({ size }: { size: number }) {
  return (
    <svg
      aria-hidden="true"
      data-app-mark=""
      width={size}
      height={size}
      viewBox={markViewBox}
      style={{ color: "var(--vc-fg-0)", flexShrink: 0 }}
    >
      {markPaths.map(({ d, opacity }) => (
        <path
          key={d}
          d={d}
          fill="currentColor"
          fillOpacity={opacity}
          stroke="currentColor"
          strokeOpacity={opacity}
          strokeWidth={markStrokeWidth}
          strokeLinejoin="round"
        />
      ))}
    </svg>
  );
}
