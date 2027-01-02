import { execFileSync } from 'node:child_process'
import { copyFile, mkdir, rm, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { extract } from '@electron-internal/extract-zip'
import builder from 'electron-builder'
import { getMakeNsisPath } from 'app-builder-lib/out/toolsets/windows.js'
import { artwork } from '../build/artwork.mjs'
import { cache, host, output, prepare, project, sha256 } from './runtime.mjs'
import pkg from '../package.json' with { type: 'json' }

const [action, target = host] = process.argv.slice(2)
const windows = target === 'win32-x64'
const exe = windows ? '.exe' : ''
const { Arch, Platform, build } = builder

async function dev(zip) {
  if (host !== target) throw new Error('Use a native desktop target for npm start.')
  const dir = join(cache, 'electron', target)
  await rm(dir, { force: true, recursive: true })
  await mkdir(dir, { recursive: true })
  await extract(zip, { dir })
  const binary = join(dir, windows ? 'electron.exe' : 'Electron.app/Contents/MacOS/Electron')
  execFileSync(binary, [project], { stdio: 'inherit' })
}

async function dist({ name, runtime, archive }) {
  const platform = windows ? Platform.WINDOWS : Platform.MAC
  const arch = target.endsWith('arm64') ? Arch.arm64 : Arch.x64
  const staging = join(cache, 'build', target)
  const signer = process.env.KEA_MAC_IDENTITY || '-'
  const nsis = '1.2.1'
  if (windows && process.platform === 'win32' && !process.env.ELECTRON_BUILDER_NSIS_DIR) {
    // Pass the verified bundle's compiler directly to electron-builder. The .cmd
    // launcher on Windows re-parses quoted version strings containing spaces.
    const compiler = await getMakeNsisPath(nsis)
    process.env.ELECTRON_BUILDER_NSIS_DIR = join(dirname(compiler.path), 'windows')
  }
  const config = {
    appId: 'com.mushantech.kea',
    productName: pkg.productName,
    directories: { output: staging },
    publish: null,
    npmRebuild: false,
    asar: true,
    asarUnpack: [],
    electronDist: archive,
    electronVersion: pkg.devDependencies.electron,
    electronFuses: {
      runAsNode: false,
      enableNodeOptionsEnvironmentVariable: false,
      enableNodeCliInspectArguments: false,
      enableEmbeddedAsarIntegrityValidation: true,
      onlyLoadAppFromAsar: true,
      grantFileProtocolExtraPrivileges: false,
    },
    files: [
      'main.mjs',
      'main/*.mjs',
      'preload-*.cjs',
      'accounts/*.mjs',
      'accounts/*/*.mjs',
      '!accounts/tests/**',
      'connection/*.{html,mjs,js,css,svg}',
      'quality/*.mjs',
      '!quality/prepare.mjs',
      'quality/vendor/fingerprint-core.mjs',
      'quality/vendor/unified_bank.json',
      'quality/vendor/LICENSE',
      { from: 'build/generated', to: 'build/generated', filter: ['kea.svg'] },
    ],
    extraResources: [
      {
        from: runtime,
        to: '.',
        filter: [
          'bin/kea' + exe,
          'bin/ant' + exe,
          'licenses/ant-LICENSE',
          'licenses/ant-LICENSE-MIT',
          'licenses/smol-toml-LICENSE',
          ...(windows ? ['git/**/*'] : ['bin/kea-input']),
        ],
      },
      { from: 'build/NOTICES.md', to: 'licenses/NOTICES.md' },
    ],
    afterPack: async ({ appOutDir, packager }) => {
      // A custom electronDist keeps Electron's demo archive by default.
      await rm(join(packager.getResourcesDir(appOutDir), 'default_app.asar'), { force: true })
      await rm(join(appOutDir, 'version'), { force: true })
    },
    mac: {
      icon: 'build/generated/icon.png',
      category: 'public.app-category.developer-tools',
      identity: signer,
      hardenedRuntime: signer !== '-',
      notarize: signer !== '-',
    },
    dmg: {
      title: 'Kea',
      artifactName: name,
      icon: null,
      writeUpdateInfo: false,
      background: 'build/generated/install.png',
      iconSize: 128,
      iconTextSize: 14,
      contents: [
        { x: 166, y: 178 },
        { x: 474, y: 178, type: 'link', path: '/Applications' },
      ],
    },
    win: {
      icon: 'build/generated/windows.png',
      signExecutable: Boolean(process.env.CSC_LINK || process.env.WIN_CSC_LINK),
    },
    toolsets: { nsis },
    nsis: {
      artifactName: name,
      oneClick: true,
      perMachine: false,
      allowElevation: false,
      packElevateHelper: false,
      deleteAppDataOnUninstall: false,
      createDesktopShortcut: true,
      createStartMenuShortcut: true,
      differentialPackage: false,
    },
  }
  await build({
    projectDir: project,
    targets: platform.createTarget(windows ? 'nsis' : 'dmg', arch),
    publish: 'never',
    config,
  })
  await mkdir(output, { recursive: true })
  const file = join(output, name)
  await copyFile(join(staging, name), file)
  await writeFile(file + '.sha256', (await sha256(file)) + '  ' + name + '\n')
  console.log('Created ' + file)
}

process.chdir(project)
execFileSync(process.execPath, ['quality/prepare.mjs'], { stdio: 'inherit' })
await artwork()
const runtime = await prepare(target)
if (action === 'start') await dev(runtime.archive)
else await dist(runtime)
