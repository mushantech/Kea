// Pinned MIT-licensed local scorer and bank from github.com/xqy2006/ModelTrace.
// Upgrade these as a unit. The bank format and scoring implementation are coupled.
import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'

export const revision = '9dfc8ae9e6a162b5a7f27e088bf7db7e2ecca6ab'
export const vendor = new URL('./vendor/', import.meta.url)
export const assets = [
  {
    name: 'fingerprint-core.mjs',
    bytes: 115509,
    path: 'static/fingerprint-core.js',
    sha256: '9157015eff889a6dbd8c3a926947610a007609918cc34bbd3d6aa2dc5baa59bf',
  },
  {
    name: 'unified_bank.json',
    bytes: 3067754,
    path: 'static/data/unified_bank.json',
    sha256: '8d5484b9e67df606d9bf00e59525be43c03386760176a13c42d92d37f723334a',
  },
  {
    name: 'LICENSE',
    bytes: 1064,
    path: 'LICENSE',
    sha256: '238afb57e498990742f84b9ce6167b4e256ac06104a9938ce953bc41c14bea51',
  },
]

export function verify(asset, bytes) {
  if (
    bytes.length !== asset.bytes ||
    createHash('sha256').update(bytes).digest('hex') !== asset.sha256
  ) {
    throw new Error('ModelTrace checksum mismatch for ' + asset.path)
  }
  return bytes
}

export async function readAsset(asset) {
  return verify(asset, await readFile(new URL(asset.name, vendor)))
}
