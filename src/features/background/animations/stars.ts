import type { Config } from "./simulation";

export function create({ width, height, density, speed, colors, rng }: Config) {
  const particles = Array.from(
    { length: { low: 60, medium: 120, high: 200 }[density] },
    () => ({
      x: rng() * width,
      y: rng() * height,
      radius: 0.4 + rng() * 1.4,
      phase: rng() * Math.PI * 2,
      rate: 0.45 + rng() * 1.1,
    }),
  );
  let elapsed = 0;
  function step(dtMs: number) {
    if (dtMs <= 0) return;
    const dt = (dtMs / 1000) * speed;
    elapsed += dt;
    for (const point of particles) {
      point.x = (point.x + 3 * dt) % (width || 1);
      point.y = (point.y + 1.4 * dt) % (height || 1);
    }
  }
  function draw(ctx: CanvasRenderingContext2D) {
    ctx.save();
    ctx.fillStyle = colors[0] ?? "#fff";
    for (const point of particles) {
      ctx.globalAlpha =
        0.2 + (0.6 * (Math.sin(elapsed * point.rate + point.phase) + 1)) / 2;
      ctx.beginPath();
      ctx.arc(point.x, point.y, point.radius, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.restore();
  }
  return { particles, step, draw };
}
