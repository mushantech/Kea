import { randomUUID } from 'node:crypto'
import { canEncrypt, replaceEncrypted } from '../main/private-file.mjs'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { ChannelError, requireValue } from './channel.mjs'

// One atomic, OS-encrypted snapshot binds every saved key to its endpoint.
// Failure to decrypt never turns an existing store into an empty setup.
export function localStore(root, storage) {
  const file = join(root, 'channels.v1')
  async function secure() {
    requireValue(
      await canEncrypt(storage),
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
      try {
        await replaceEncrypted(file, storage, state)
      } catch {
        throw new ChannelError(
          'Could not save channels. Check disk space and application data permissions.',
        )
      }
    },
  }
}
