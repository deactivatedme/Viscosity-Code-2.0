import type { Config } from "./simulation";

interface Petal {
  x: number;
  y: number;
  size: number;
  fall: number;
  sway: number;
  phase: number;
  rotation: number;
  spin: number;
  tumble: number;
  tumbleSpeed: number;
  opacity: number;
  variant: number;
  color: string;
}

export function create(config: Config) {
  const { width, height, density, speed, colors, rng } = config;
  let elapsed = 0;
  const initial = (entering = false): Petal => {
    const size = 8 + 10 * rng();
    return {
      x: rng() * width,
      y: entering ? -size * (1 + rng() * 2) : rng() * height,
      size,
      fall: 24 + rng() * 42,
      sway: 6 + rng() * 13,
      phase: rng() * Math.PI * 2,
      rotation: rng() * Math.PI * 2,
      spin: (rng() - 0.5) * 2,
      tumble: rng() * Math.PI * 2,
      tumbleSpeed: 1 + rng() * 2,
      opacity: 0.5 + rng() * 0.45,
      variant: Math.floor(rng() * 3),
      color: colors[Math.floor(rng() * colors.length)] ?? "#fff",
    };
  };
  const particles = Array.from(
    { length: { low: 40, medium: 80, high: 140 }[density] },
    () => initial(),
  );

  function step(dtMs: number) {
    if (dtMs <= 0) return;
    const dt = (dtMs / 1000) * speed;
    elapsed += dt;
    const wind = Math.sin(elapsed * 0.23) * 9 + Math.sin(elapsed * 0.079) * 6;
    for (const petal of particles) {
      petal.x +=
        (wind + Math.sin(elapsed * 1.4 + petal.phase) * petal.sway) * dt;
      petal.y += petal.fall * dt;
      petal.rotation += petal.spin * dt;
      petal.tumble += petal.tumbleSpeed * dt;
      if (
        petal.y > height + petal.size ||
        petal.x < -petal.size ||
        petal.x > width + petal.size
      ) {
        Object.assign(petal, initial(true));
      }
    }
  }

  function draw(ctx: CanvasRenderingContext2D) {
    for (const petal of particles) {
      const half = petal.size / 2;
      const breadth = [0.6, 0.76, 0.49][petal.variant];
      ctx.save();
      ctx.translate(petal.x, petal.y);
      ctx.rotate(petal.rotation);
      ctx.scale(Math.cos(petal.tumble), 1);
      ctx.globalAlpha = petal.opacity;
      ctx.fillStyle = petal.color;
      ctx.beginPath();
      ctx.moveTo(-half * 0.18, -half);
      ctx.bezierCurveTo(
        -half * (breadth + 0.5),
        -half * 0.85,
        -half * breadth,
        half * 0.85,
        0,
        half,
      );
      ctx.bezierCurveTo(
        half * breadth,
        half * 0.85,
        half * (breadth + 0.35),
        -half * 0.92,
        half * 0.22,
        -half,
      );
      ctx.lineTo(0, -half * 0.76);
      ctx.closePath();
      ctx.fill();
      ctx.restore();
    }
  }

  return { particles, step, draw };
}
