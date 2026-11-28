export type Density = "low" | "medium" | "high";
export interface Config {
  width: number;
  height: number;
  density: Density;
  speed: number;
  colors: readonly string[];
  rng(): number;
}
export interface Simulation {
  step(dtMs: number): void;
  draw(ctx: CanvasRenderingContext2D): void;
}

export function seededRandom(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 4294967296;
  };
}
