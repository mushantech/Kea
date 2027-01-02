import { randomUUID } from 'node:crypto'
import { mkdir, open, readFile, rename, rm } from 'node:fs/promises'
import { join } from 'node:path'
import { ChannelError, requireValue } from './channel.mjs'

// One atomic, OS-encrypted snapshot binds every saved key to its endpoint.
// Failure to decrypt never turns an existing store into an empty setup.
export function localStore(root, storage) {
  const file = join(root, 'channels.v1')
  async function secure() {
    requireValue(
      (await storage.isAsyncEncryptionAvailable()) &&
        storage.getSelectedStorageBackend?.() !== 'basic_text',
      'Unlock the system credential store and reopen Kea. No API key was saved.',
    )
  }
  return {
    async load() {
      let data
      try {
        data = await readFile(file)
      } catch (error) {
        if (error.code === 'ENOENT')
          return {
            version: 1,
            host: randomUUID(),
            channels: [],
            active: null,
            protection: 'failures',
          }
        throw new ChannelError(
          'Kea cannot read saved channels. Check the application data folder and reopen Settings.',
        )
      }
      await secure()
      try {
        const { result } = await storage.decryptStringAsync(data)
        const state = JSON.parse(result)
        if (state.version === 1 && Array.isArray(state.channels)) return state
      } catch {}
      throw new ChannelError(
        'Saved channels could not be unlocked. Reopen Kea under the original OS account. The existing file was preserved.',
      )
    },
    async save(state) {
      await secure()
      const encrypted = await storage.encryptStringAsync(JSON.stringify(state))
      const temp = file + '.' + randomUUID()
      await mkdir(root, { recursive: true, mode: 0o700 })
      try {
        const handle = await open(temp, 'wx', 0o600)
        try {
          await handle.writeFile(encrypted)
          await handle.sync()
        } finally {
          await handle.close()
        }
        await rename(temp, file)
      } catch {
        throw new ChannelError(
          'Could not save channels. Check disk space and application data permissions.',
        )
      } finally {
        await rm(temp, { force: true }).catch(() => {})
      }
    },
  }
}
