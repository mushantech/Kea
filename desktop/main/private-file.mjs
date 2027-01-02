import { randomUUID } from 'node:crypto'
import { mkdir, open, rename, rm } from 'node:fs/promises'
import { dirname } from 'node:path'

// A single encrypted snapshot replaces the prior one only after the file
// is flushed. Never fall back to Chromium's plaintext storage backend.
export async function canEncrypt(storage) {
  return (
    (await storage.isAsyncEncryptionAvailable()) &&
    storage.getSelectedStorageBackend?.() !== 'basic_text'
  )
}

export async function replaceEncrypted(file, storage, state) {
  const encrypted = await storage.encryptStringAsync(JSON.stringify(state))
  const temp = file + '.' + randomUUID()
  await mkdir(dirname(file), { recursive: true, mode: 0o700 })
  try {
    const handle = await open(temp, 'wx', 0o600)
    try {
      await handle.writeFile(encrypted)
      await handle.sync()
    } finally {
      await handle.close()
    }
    await rename(temp, file)
  } finally {
    await rm(temp, { force: true }).catch(() => {})
  }
}
