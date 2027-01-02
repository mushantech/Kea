// Build-time only. Desktop evaluation never fetches code or reference data.
import { mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { assets, readAsset, revision, vendor, verify } from './assets.mjs'

const base = 'https://raw.githubusercontent.com/xqy2006/ModelTrace/' + revision + '/'
async function download(asset) {
  const res = await fetch(base + asset.path, {
    redirect: 'error',
    signal: AbortSignal.timeout(60000),
  })
  if (!res.ok)
    throw new Error('Cannot fetch ModelTrace ' + asset.path + ' (HTTP ' + res.status + ')')
  const data = Buffer.alloc(asset.bytes)
  let used = 0
  for await (const chunk of res.body) {
    if (used + chunk.byteLength > data.length) throw new Error('Oversized ModelTrace file.')
    data.set(chunk, used)
    used += chunk.byteLength
  }
  return data.subarray(0, used)
}

async function obtain(asset) {
  const root = process.env.KEA_MODELTRACE_DIR
  if (root) return verify(asset, await readFile(join(root, asset.path)))
  // Retry one transient network failure. A checksum failure must stop the build.
  const data = await download(asset).catch((error) => {
    if (error instanceof TypeError || error.name === 'TimeoutError') return download(asset)
    throw error
  })
  return verify(asset, data)
}

async function prepare(asset) {
  try {
    await readAsset(asset)
    return
  } catch (error) {
    if (process.argv.includes('--check')) throw error
  }
  const bytes = await obtain(asset)
  const tmp = new URL(asset.name + '.' + process.pid + '.tmp', vendor)
  try {
    await writeFile(tmp, bytes, { flag: 'wx' })
    await rename(tmp, new URL(asset.name, vendor))
  } finally {
    await rm(tmp, { force: true })
  }
  await readAsset(asset)
}

if (!process.argv.includes('--check')) await mkdir(vendor, { recursive: true })
for (const asset of assets) await prepare(asset)
console.log('Verified ModelTrace ' + revision.slice(0, 12) + ' (engine, bank and license)')
