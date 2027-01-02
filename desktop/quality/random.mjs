// Separate deterministic streams keep an individual task reproducible when
// a different task changes its draw count. Seeds are public test metadata.
import { createHash } from 'node:crypto'

export function sampler(seed, task) {
  let draw = 0
  function integer(lo, hi) {
    const bytes = createHash('sha256')
      .update(JSON.stringify([String(seed), task, draw++]))
      .digest()
    return lo + Math.floor((bytes.readUInt32BE() / 2 ** 32) * (hi - lo + 1))
  }
  function shuffle(items) {
    const copy = Array.from(items)
    for (let i = copy.length - 1; i > 0; --i) {
      const j = integer(0, i)
      ;[copy[i], copy[j]] = [copy[j], copy[i]]
    }
    return copy
  }
  return { integer, shuffle }
}
