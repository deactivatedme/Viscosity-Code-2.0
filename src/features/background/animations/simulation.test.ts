import { expect, test } from "vitest";
import { create as petals } from "./petals";
import { create as stars } from "./stars";
import { seededRandom } from "./simulation";

for (const [name, create, counts] of [
  ["petals", petals, [40, 80, 140]],
  ["stars", stars, [60, 120, 200]],
] as const) {
  test(`${name} uses seeded density, moves and keeps a stable population`, () => {
    (["low", "medium", "high"] as const).forEach((density, index) => {
      const config = {
        width: 50,
        height: 30,
        density,
        speed: 1,
        colors: ["#fff"],
        rng: seededRandom(12),
      };
      const sim = create(config);
      expect(sim.particles).toHaveLength(counts[index]);
      const before = sim.particles.map((particle) => [particle.x, particle.y]);
      const same = create({ ...config, rng: seededRandom(12) });
      expect(
        same.particles.map((particle) => [particle.x, particle.y]),
      ).toEqual(before);
      sim.step(0);
      expect(sim.particles.map((particle) => [particle.x, particle.y])).toEqual(
        before,
      );
      sim.step(100);
      expect(
        sim.particles.map((particle) => [particle.x, particle.y]),
      ).not.toEqual(before);
      for (let frame = 0; frame < 160; frame++) sim.step(100);
      expect(sim.particles).toHaveLength(counts[index]);
    });
  });
}
