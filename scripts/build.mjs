import { spawnSync } from 'node:child_process'
import { copyFile, mkdir, stat } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const project = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const target = resolve(project, 'target')
const result = spawnSync(
  'cargo',
  [
    'component',
    'build',
    '--manifest-path',
    resolve(project, 'Cargo.toml'),
    '--target',
    'wasm32-unknown-unknown',
    '--release',
    '--locked'
  ],
  { cwd: project, stdio: 'inherit', env: { ...process.env, CARGO_TARGET_DIR: target } }
)
if (result.error) throw result.error
if (result.status !== 0) process.exit(result.status ?? 1)

const wasm = resolve(target, 'wasm32-unknown-unknown/release/nons_adapter_subsonic.wasm')
if ((await stat(wasm)).size > 32 * 1024 * 1024)
  throw new Error('Adapter exceeds component size limit')

const output = resolve(project, 'dist')
await mkdir(output, { recursive: true })
await copyFile(wasm, resolve(output, 'adapter.component.wasm'))
await copyFile(resolve(project, 'manifest.json'), resolve(output, 'manifest.json'))
console.log(`Built Rust Subsonic adapter: ${resolve(output, 'adapter.component.wasm')}`)
