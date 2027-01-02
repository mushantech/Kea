import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { Resvg } from '@resvg/resvg-js'

const output = join(import.meta.dirname, 'generated')
const render = (svg) => new Resvg(svg).render().asPng()

export async function artwork() {
  await mkdir(output, { recursive: true })
  const icon = await readFile(join(import.meta.dirname, 'kea.svg'), 'utf8')
  await writeFile(join(output, 'kea.svg'), icon)
  await writeFile(join(output, 'icon.png'), render(icon))
  // The Windows taskbar has less room for transparent margins than the Dock.
  const compact = icon.replace('viewBox="0 0 256 256"', 'viewBox="16 16 224 224"')
  await writeFile(join(output, 'windows.png'), render(compact))
  const installer =
    '<svg xmlns="http://www.w3.org/2000/svg" width="640" height="380">' +
    '<defs><linearGradient id="dawn" x2="1" y2=".85"><stop stop-color="#f7f9fc"/><stop stop-color="#e2f5f9" offset="1"/></linearGradient></defs>' +
    '<path fill="url(#dawn)" d="M0 0H640V380H0Z"/>' +
    '<circle cx="590" cy="20" r="134" fill="#fff8e1" opacity=".7"/><circle cx="37" cy="399" r="143" fill="#bdebf1" opacity=".55"/>' +
    '<path d="M288 178h64m-17-17 17 17-17 17" fill="none" stroke="#388095" stroke-linecap="round" stroke-linejoin="round" stroke-width="5"/>' +
    '<text x="320" y="64" fill="#233a4f" font-family="Helvetica Neue" font-size="20" font-weight="500" text-anchor="middle">Drag Kea to Applications</text>' +
    '</svg>'
  await writeFile(join(output, 'install.png'), render(installer))
}
