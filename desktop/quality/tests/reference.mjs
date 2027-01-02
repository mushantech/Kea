// Optional, offline regression test on the pinned project's public reference
// sequences. This deliberately replays in-bank data. It cannot assess real-world
// accuracy or evaluate the effect of translating the challenge into English.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { openScorer } from '../fingerprint.mjs'
import { evaluate } from '../index.mjs'

const root = process.env.KEA_MODELTRACE_DIR
if (!root)
  throw new Error('Set KEA_MODELTRACE_DIR to a checkout of the pinned ModelTrace revision.')
const files = {
  gpt: '9e588c0a22bd33fa7a7026db179d495e1704d8d16ba06cc9e80f41bce1cac844',
  claude: '13e5a9b266fefb96282e9857a53e3b408146dade66ca6220fa593fdff270d8a8',
}
const { bank } = await openScorer()
const packets = new Map()
for (const [family, digest] of Object.entries(files)) {
  const data = await readFile(join(root, 'data', family + '_reference.jsonl'))
  assert.equal(createHash('sha256').update(data).digest('hex'), digest)
  for (const line of data.toString('utf8').trim().split('\n')) {
    const entry = JSON.parse(line)
    if (entry.parsed_count <= 220 || entry.parsed_count >= 450) continue
    const packet = packets.get(entry.model_id) ?? []
    if (packet.length < 3) packet.push(entry.text)
    packets.set(entry.model_id, packet)
  }
}
async function replay(recorded, model) {
  const responses = Array.from(packets.get(recorded))
  assert.equal(responses.length, 3)
  const out = await evaluate({
    mode: 'fingerprint',
    model,
    seed: 0,
    query: async () => responses.shift(),
  })
  assert.equal(out.valid, 3)
  assert.equal(out.detected, recorded)
  assert.equal(out.candidate, recorded)
  return out
}
for (const { id } of bank.models) {
  const out = await replay(id, id)
  assert.equal(out.status, 'pass')
  assert.equal(out.match, 'exact')
}
for (const [model, match, status] of [
  ['openai/gpt-5.5', 'exact', 'pass'],
  ['gpt-5.4', 'family', 'review'],
  ['claude-opus-4-8', 'different', 'review'],
  ['custom-alias', 'unknown', 'inconclusive'],
]) {
  const out = await replay('gpt-5.5', model)
  assert.equal(out.match, match)
  assert.equal(out.status, status)
}
console.log(
  'Offline in-bank regression passed for ' +
    bank.models.length +
    ' fingerprint profiles and 4 claim variants. This is a wiring test only.',
)
