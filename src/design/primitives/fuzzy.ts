export interface FuzzyMatch {
  score: number;
  indices: number[];
}

export function fuzzy(query: string, target: string): FuzzyMatch | undefined {
  if (!query) return { score: 0, indices: [] };
  const lower = target.toLowerCase();
  const needle = query.toLowerCase();
  let previous: (FuzzyMatch | undefined)[] = [];
  for (let j = 0; j < needle.length; j++) {
    const current: (FuzzyMatch | undefined)[] = [];
    let best: FuzzyMatch | undefined;
    for (let i = 0; i < target.length; i++) {
      const older = previous[i - 2];
      if (older && (!best || older.score > best.score)) best = older;
      if (lower[i] !== needle[j]) continue;
      const boundary =
        i === 0 ||
        /[\s_:/.-]/.test(target[i - 1]) ||
        (/[a-z]/.test(target[i - 1]) && /[A-Z]/.test(target[i]));
      const bonus = 10 + (boundary ? 9 : 0);
      if (j === 0) {
        current[i] = { score: bonus - i * 0.15, indices: [i] };
      } else {
        const adjacent = previous[i - 1];
        const contiguous = adjacent ? adjacent.score + 12 : -Infinity;
        const back = contiguous >= (best?.score ?? -Infinity) ? adjacent : best;
        if (back)
          current[i] = {
            score: bonus + Math.max(contiguous, best?.score ?? -Infinity),
            indices: [...back.indices, i],
          };
      }
    }
    previous = current;
  }
  let match: FuzzyMatch | undefined;
  for (const candidate of previous) {
    if (candidate && (!match || candidate.score > match.score))
      match = candidate;
  }
  return match && { ...match, score: match.score - target.length * 0.15 };
}
