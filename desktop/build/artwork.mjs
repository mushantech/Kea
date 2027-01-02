import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { Resvg } from '@resvg/resvg-js'

const output = join(import.meta.dirname, 'generated')
const render = (svg) => new Resvg(svg).render().asPng()

export async function artwork() {
  await mkdir(output, { recursive: true })
  const original = await readFile(join(import.meta.dirname, '../../src/ui/kea.svg'), 'utf8')
  await writeFile(join(output, 'kea.svg'), original)
  const bird = original.slice(original.indexOf('>') + 1, original.lastIndexOf('</svg>'))
  const icon =
    '<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 256 256">' +
    '<defs><linearGradient id="paper" x2=".35" y2="1"><stop stop-color="#fffcf3"/><stop offset=".65" stop-color="#edfcfc"/><stop offset="1" stop-color="#c6f1f9"/></linearGradient>' +
    '<filter id="depth" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="4"/></filter></defs>' +
    '<rect x="24" y="30" width="208" height="208" rx="49" fill="#003c5e" opacity=".25" filter="url(#depth)"/>' +
    '<rect x="24" y="24" width="208" height="208" rx="49" fill="url(#paper)" stroke="#fff" stroke-width="1.5"/>' +
    '<g transform="translate(25 32) scale(.804)">' +
    bird +
    '</g></svg>'
  await writeFile(join(output, 'icon.png'), render(icon))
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
