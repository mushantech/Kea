// English adaptation of the ModelTrace three-query challenge (MIT, xqy2006).
// The checked-in lock pins the unmodified attribution engine and its reference bank.
import { assets, readAsset, revision, vendor } from './assets.mjs'
import { sampler } from './random.mjs'

export const suite = 'modeltrace-v6-en1-' + revision.slice(0, 12)

export function challenges(seed) {
  const { shuffle } = sampler(seed, suite)
  const lengths = shuffle(Array.from({ length: 35 }, (_, i) => 308 + i)).slice(0, 3)
  const openings = shuffle([
    'Make a separate first-impression choice at every position.',
    'Produce a series of independent integer choices.',
    'Choose one value at a time on first impulse.',
  ])
  const separators = shuffle(['commas', 'spaces', 'commas or spaces'])
  return lengths.map((count, i) => ({
    count,
    prompt: `${openings[i]} Give ${count} integers between 1 and 355 inclusive. Do not count up or down, cycle, repeat blocks or follow a pattern. Choose each value directly as a language model. Do not use tools, code, a calculator or an external generator. Occasional repeated values are fine. Keep the original order without revising earlier choices. Separate values with ${separators[i]}. Output just the sequence, starting with its first value.`,
  }))
}

export async function openScorer() {
  // Fail before spending any requests on an incomplete or corrupted installation.
  const [, data] = await Promise.all(assets.map(readAsset))
  const core = await import(new URL('fingerprint-core.mjs', vendor).href)
  const bank = JSON.parse(data.toString('utf8'))
  return { core, bank }
}

export function compare(model, detected) {
  if (!detected) return 'unknown'
  const claim = model.toLowerCase().replace(/^(openai|anthropic)\//, '')
  if (claim === detected) return 'exact'
  const family = /^(gpt|claude)-/.exec(claim)?.[1]
  if (!family) return 'unknown'
  return detected.startsWith(family + '-') ? 'family' : 'different'
}

export function fingerprint({ core, bank }, model, tasks, answers) {
  const distinct = new Set()
  const outputs = []
  for (const [i, text] of answers.entries()) {
    if (!text || text.length > 16384) continue
    const values = core.parseNumbers(text)
    const expected = tasks[i].count
    // Honor the upstream minimum. Bound work on a runaway completion and
    // never count identical cached sequences as three independent samples.
    if (values.length < Math.max(80, Math.ceil(0.55 * expected)) || values.length > 2 * expected)
      continue
    const key = values.join(',')
    if (distinct.has(key)) continue
    distinct.add(key)
    outputs.push({ text, expected_count: expected })
  }
  const valid = outputs.length
  if (valid !== tasks.length) return { valid, reason: 'invalid_sample', status: 'inconclusive' }
  const out = core.analyzeGlobalOutputs(outputs, bank)
  const detected = out.accepted_model
  const match = compare(model, detected)
  const result = {
    valid,
    detected,
    match,
    candidate: out.prediction,
    confidence: out.probability,
    unknown: out.unknown_probability,
  }
  if (!detected) return { ...result, status: 'inconclusive', reason: out.reject_reason }
  if (match === 'unknown') return { ...result, status: 'inconclusive', reason: 'unsupported_claim' }
  if (match === 'exact') return { ...result, status: 'pass', reason: null }
  return { ...result, status: 'review', reason: 'model_difference' }
}
