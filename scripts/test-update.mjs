import { generateKeyPairSync, createHash } from "node:crypto"
import { execFileSync } from "node:child_process"
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { strict as assert } from "node:assert"

const [archives, version, commit] = process.argv.slice(2)
assert.match(version, /^\d+\.\d+\.\d+$/)
assert.match(commit, /^[a-f0-9]{64}$/)
const dir = mkdtempSync(join(tmpdir(), "syntra-signed-"))
for (const part of ["assets", "packages", "docs/releases"]) mkdirSync(join(dir, part), { recursive: true })
const notes = "docs/releases/" + version + ".md"
copyFileSync(notes, join(dir, notes))
const { publicKey, privateKey } = generateKeyPairSync("ed25519")
const pub = Buffer.from(publicKey.export({ format: "jwk" }).x, "base64url").toString("base64")
writeFileSync(join(dir, "assets/update.pub"), pub)
const repository = "brano-san/syntra"
const release = "https://github.com/" + repository + "/releases"
const tag = "v" + version
const assets = ["windows.zip", "linux.tar.gz"].map(platform => {
    const name = "syntra-" + version + "-x86_64-" + platform
    const path = join(archives, name)
    const bytes = readFileSync(path)
    copyFileSync(path, join(dir, "packages", name))
    const digest = "sha256:" + createHash("sha256").update(bytes).digest("hex")
    return { name, state: "uploaded", digest, size: bytes.length, browser_download_url: release + "/download/" + tag + "/" + name }
})
writeFileSync(join(dir, "release.json"), JSON.stringify({ tag_name: tag, html_url: release + "/tag/" + tag, draft: false, prerelease: false, assets }))
writeFileSync(join(dir, "commit"), commit)
const signer = resolve(".github/release/manifest.mjs")
const env = { GITHUB_REF_NAME: tag, GITHUB_REPOSITORY: repository, GITHUB_SHA: commit }
const secret = privateKey.export({ format: "der", type: "pkcs8" }).toString("base64")
execFileSync(process.execPath, [signer, "sign"], { cwd: dir, env: { ...env, SYNTRA_UPDATE_KEY: secret } })
execFileSync(process.execPath, [signer, "verify"], { cwd: dir, env })
console.log(dir)
