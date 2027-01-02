// Original, seeded tasks. Ground truth is computed locally, without a judge model.
import { sampler } from './random.mjs'

export const suite = 'kea-reasoning-v1'
const letters = [...'ABCDEFG']
function triples(items) {
  const groups = []
  for (let i = 0; i < items.length; i++)
    for (let j = i + 1; j < items.length; j++)
      for (let k = j + 1; k < items.length; k++) groups.push([items[i], items[j], items[k]])
  return groups
}

function schedules({ integer, shuffle }) {
  const order = shuffle(letters)
  const edges = order.slice(2).map((job, i) => [order[integer(0, i + 1)], job])
  const extra = []
  for (const job of order.slice(2))
    for (const prior of order.slice(0, order.indexOf(job)))
      if (!edges.some(([a, b]) => a === prior && b === job)) extra.push([prior, job])
  edges.push(...shuffle(extra).slice(0, 3))
  function count(left) {
    if (!left.length) return 1
    let total = 0
    for (const job of left) {
      if (edges.some(([a, b]) => b === job && left.includes(a))) continue
      total += count(left.filter((x) => x !== job))
    }
    return total
  }
  const rules = shuffle(edges).map(([a, b]) => a + ' before ' + b)
  return {
    prompt: `Schedule jobs A through G in one line, each exactly once. The only constraints are ${rules.join(', ')}. How many different schedules are possible?`,
    answer: count(letters),
  }
}

function tolls({ integer, shuffle }) {
  const stops = ['A', ...shuffle('BCDEF'), 'G']
  const edges = [
    [0, 1],
    [0, 2],
    [0, 3],
    [1, 2],
    [1, 4],
    [2, 4],
    [2, 5],
    [3, 4],
    [3, 5],
    [4, 5],
    [4, 6],
    [5, 6],
  ].map(([a, b]) => [a, b, integer(4, 22)])
  const regular = stops.map(() => Infinity)
  const discounted = stops.map(() => Infinity)
  regular[0] = 0
  // Edges are in topological order before the prompt is shuffled.
  for (const [a, b, cost] of edges) {
    discounted[b] = Math.min(discounted[b], regular[a], discounted[a] + cost)
    regular[b] = Math.min(regular[b], regular[a] + cost)
  }
  const roads = shuffle(edges).map(([a, b, w]) => stops[a] + ' to ' + stops[b] + ' costs ' + w)
  return {
    prompt: `Travel from A to G. Every road is one-way and you must use exactly one voucher that makes one road free. The roads are ${roads.join(', ')}. What is the minimum total cost?`,
    answer: discounted.at(-1),
  }
}

function grid({ shuffle }) {
  const cells = [2, 3, 4, 5].flatMap((r) => [2, 3, 4, 5].map((c) => '(' + r + ',' + c + ')'))
  const blocked = shuffle(cells).slice(0, 4)
  function count(r, c, needDiagonal) {
    if (r > 6 || c > 6 || blocked.includes('(' + r + ',' + c + ')')) return 0
    if (r === 6 && c === 6) return needDiagonal ? 0 : 1
    return (
      count(r + 1, c, needDiagonal) +
      count(r, c + 1, needDiagonal) +
      (needDiagonal ? count(r + 1, c + 1, false) : 0)
    )
  }
  return {
    prompt: `On a 6 by 6 grid go from (1,1) to (6,6). Each move adds 1 to the row or adds 1 to the column. Exactly once you must instead add 1 to both in the same move. Only landing cells matter. Never land on ${blocked.join(', ')}. How many distinct paths are there?`,
    answer: count(1, 1, true),
  }
}

function transfer({ integer }) {
  const left = integer(17, 28),
    right = integer(12, 21)
  const onEven = integer(2, 5),
    onThird = integer(1, 4)
  const moves = Array.from({ length: 7 }, () => integer(2, 8))
  let a = left,
    b = right
  for (const [i, move] of moves.entries()) {
    const shift = a >= b ? move : -move
    a -= shift
    b += shift
    if ((i + 1) % 2 === 0) a += onEven
    if (a % 3 === 0) b += onThird
  }
  return {
    prompt: `Bins A and B start with ${left} and ${right} beads respectively. Rounds 1 through 7 transfer ${moves.join(', ')} beads respectively. First transfer that round's amount from the fuller bin to the other bin, choosing A as the source on a tie. Then on even rounds add ${onEven} new beads to A. Finally, every round, if the updated count in A is divisible by 3, add ${onThird} new beads to B. What is 3 times the final count in A plus 2 times the final count in B?`,
    answer: 3 * a + 2 * b,
  }
}

function packing({ integer, shuffle }) {
  const items = [...'ABCDEF'].map((id) => ({ id, weight: integer(3, 14), value: integer(7, 39) }))
  const [a, b, c, d] = shuffle(items)
  const bonus = integer(8, 22)
  const choices = triples(items)
    .filter((x) => !x.includes(a) || !x.includes(b))
    .map((x) => ({
      weight: x.reduce((n, item) => n + item.weight, 0),
      value:
        x.reduce((n, item) => n + item.value, 0) + (x.includes(c) && x.includes(d) ? bonus : 0),
    }))
  const budget = choices.map((x) => x.weight).sort((l, r) => l - r)[7]
  const list = items.map((x) => x.id + ' (' + x.weight + ', ' + x.value + ')')
  return {
    prompt: `Pick exactly three distinct packages with total weight at most ${budget}. Each pair gives (weight, points). The packages are ${list.join(', ')}. You cannot take ${a.id} and ${b.id} together. Add a single bonus of ${bonus} points if you take both ${c.id} and ${d.id}. What is the maximum total score including any bonus?`,
    answer: Math.max(...choices.filter((x) => x.weight <= budget).map((x) => x.value)),
  }
}

function reports({ integer, shuffle }) {
  const assignments = triples(letters)
  const truth = shuffle(letters).slice(0, 3)
  const faulty = integer(0, 7)
  const sum = (set, group) => group.filter((x) => set.includes(x)).length
  const clues = []
  let possible = assignments
  // Add true clues until the intended answer is unique across all 35 assignments.
  for (const group of shuffle(assignments)) {
    const actual = sum(truth, group)
    const value = clues.length === faulty ? (actual + integer(1, 3)) % 4 : actual
    clues.push({ group, value })
    if (clues.length < 8) continue
    possible = assignments.filter(
      (set) => clues.filter((clue) => sum(set, clue.group) !== clue.value).length === 1,
    )
    if (possible.length === 1) break
  }
  if (possible.length !== 1) throw new Error('Ambiguous report puzzle.')
  const ordered = shuffle(clues)
  const rows = ordered.map(
    ({ group, value }, idx) => idx + 1 + '. ' + group.join('') + ' = ' + value,
  )
  return {
    prompt: `Exactly three of lights A through G are on. Each numbered report gives the number of lights on in the named group. Exactly one report is wrong. What is its report number?\n${rows.join('\n')}`,
    answer: ordered.indexOf(clues[faulty]) + 1,
  }
}

const tasks = [
  ['ordering', 'Ordering constraints', schedules],
  ['routing', 'Minimum cost', tolls],
  ['paths', 'Grid paths', grid],
  ['state', 'State tracking', transfer],
  ['selection', 'Constrained choice', packing],
  ['logic', 'Faulty report', reports],
]

export function generateTasks(seed) {
  return tasks.map(([id, label, generate]) => {
    const { prompt, answer } = generate(sampler(seed, suite + '/' + id))
    return {
      id,
      label,
      prompt:
        prompt + '\nSolve without tools. Return only one base-10 integer with no explanation.',
      answer,
    }
  })
}

export function grade(text, answer) {
  const value = text.trim()
  return /^[0-9]{1,10}$/.test(value) && Number(value) === answer
}
