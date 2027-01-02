import assert from 'node:assert/strict'
import { test } from 'node:test'
import { generateTasks, grade } from '../reasoning.mjs'
import { challenges } from '../fingerprint.mjs'

// Reconstruct the problem only from the actual prompt a model receives.
// These solvers use different strategies from the generators.
const subsets = Array.from({ length: 128 }, (_, mask) =>
  [...'ABCDEFG'].filter((_, bit) => mask & (1 << bit)),
)
const triples = subsets.filter((s) => s.length === 3)

function ordering(prompt) {
  const rules = [...prompt.matchAll(/([A-G]) before ([A-G])/g)]
  assert.equal(rules.length, 8)
  const ways = [1]
  for (let mask = 1; mask < subsets.length; mask++) {
    ways[mask] = 0
    for (const last of subsets[mask]) {
      if (rules.some(([, a, b]) => a === last && subsets[mask].includes(b))) continue
      ways[mask] += ways[mask ^ (1 << 'ABCDEFG'.indexOf(last))]
    }
  }
  return ways.at(-1)
}

function routing(prompt) {
  const roads = [...prompt.matchAll(/([A-G]) to ([A-G]) costs (\d+)/g)]
  assert.equal(roads.length, 12)
  function walk(here, cost, biggest) {
    if (here === 'G') return cost - biggest
    return Math.min(
      ...roads
        .filter(([, from]) => from === here)
        .map(([, , to, toll]) => walk(to, cost + Number(toll), Math.max(biggest, Number(toll)))),
    )
  }
  return walk('A', 0, 0)
}

function paths(prompt) {
  const blocked = new Set(prompt.split('Never land on ')[1].match(/\(\d,\d\)/g))
  assert.equal(blocked.size, 4)
  const ways = Array.from({ length: 7 }, () => Array.from({ length: 7 }, () => [0, 0]))
  ways[1][1][0] = 1
  for (let r = 1; r <= 6; r++) {
    for (let c = 1; c <= 6; c++) {
      if (blocked.has('(' + r + ',' + c + ')')) continue
      for (const used of [0, 1]) ways[r][c][used] += ways[r - 1][c][used] + ways[r][c - 1][used]
      ways[r][c][1] += ways[r - 1][c - 1][0]
    }
  }
  return ways[6][6][1]
}

function state(prompt) {
  const [, a, b] = prompt.match(/start with (\d+) and (\d+)/)
  const moves = prompt
    .match(/transfer ([0-9, ]+) beads/)[1]
    .split(', ')
    .map(Number)
  const [even, third] = [...prompt.matchAll(/add (\d+) new beads/g)].map((m) => Number(m[1]))
  assert.equal(moves.length, 7)
  const bins = [Number(a), Number(b)]
  for (let i = 0; i < moves.length; i++) {
    const from = Number(bins[1] > bins[0])
    assert.ok(bins[from] >= moves[i])
    bins[from] -= moves[i]
    bins[1 - from] += moves[i]
    if (i % 2 === 1) bins[0] += even
    if (bins[0] % 3 === 0) bins[1] += third
  }
  return 3 * bins[0] + 2 * bins[1]
}

function selection(prompt) {
  const budget = Number(prompt.match(/at most (\d+)\./)[1])
  const items = Object.fromEntries(
    [...prompt.matchAll(/([A-F]) \((\d+), (\d+)\)/g)].map(([, id, w, v]) => [
      id,
      { weight: Number(w), value: Number(v) },
    ]),
  )
  assert.equal(Object.keys(items).length, 6)
  const [, a, b] = prompt.match(/cannot take (\w) and (\w)/)
  const [, bonus, c, d] = prompt.match(/bonus of (\d+) points if you take both (\w) and (\w)/)
  let best = -Infinity
  for (const group of triples) {
    if (group.includes('G') || (group.includes(a) && group.includes(b))) continue
    const subtotal = (k) => group.reduce((sum, id) => sum + items[id][k], 0)
    if (subtotal('weight') <= budget) {
      const extra = group.includes(c) && group.includes(d) ? Number(bonus) : 0
      best = Math.max(best, subtotal('value') + extra)
    }
  }
  return best
}

function logic(prompt) {
  const rows = [...prompt.matchAll(/(\d+)\. ([A-G]{3}) = (\d+)/g)]
  assert.ok(rows.length >= 8)
  const possible = triples
    .map((lights) =>
      rows.filter(
        ([, , group, count]) => lights.filter((v) => group.includes(v)).length !== Number(count),
      ),
    )
    .filter((wrong) => wrong.length === 1)
  assert.equal(possible.length, 1)
  return Number(possible[0][0][1])
}

test('English prompts independently solve to their generated answers for 100 public seeds', () => {
  const solve = { ordering, routing, paths, state, selection, logic }
  const seen = new Set()
  for (const seed of [...Array(98).keys(), 2 ** 32 - 1, 'comparison-A']) {
    const tasks = generateTasks(seed)
    assert.deepEqual(
      tasks.map((t) => t.id),
      Object.keys(solve),
    )
    assert.deepEqual(tasks, generateTasks(seed))
    for (const { id, prompt, answer } of tasks) {
      assert.match(prompt, /^[\x20-\x7e\n]+$/)
      assert.ok(Number.isSafeInteger(answer))
      assert.equal(solve[id](prompt), answer, id + ' failed with seed ' + seed)
      assert.ok(grade(String(answer), answer))
    }
    seen.add(JSON.stringify(tasks))
    const packet = challenges(seed)
    assert.deepEqual(packet, challenges(seed))
    assert.equal(packet.length, 3)
    assert.equal(new Set(packet.map((t) => t.count)).size, 3)
    for (const { count, prompt } of packet) {
      assert.ok(count >= 308 && count <= 342)
      assert.match(prompt, /^[\x20-\x7e]+$/)
      assert.ok(prompt.includes('Give ' + count + ' integers between 1 and 355'))
    }
  }
  assert.equal(seen.size, 100)
})

test('strict exact answer scoring rejects embedded, multiple, fractional and malformed guesses', () => {
  assert.equal(grade(' \n042\t', 42), true)
  for (const text of [
    '',
    '41',
    '42.0',
    '42 or 44',
    '142',
    '0x2a',
    '4.2e1',
    '**42**',
    '42\n42',
    '42\u0000',
    '42!',
    '-42',
  ]) {
    assert.equal(grade(text, 42), false)
  }
})
