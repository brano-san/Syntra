import { createHash, createPrivateKey, createPublicKey, sign, verify } from "node:crypto"
import { readFileSync, writeFileSync } from "node:fs"
import { strict as assert } from "node:assert"

const version = process.env.GITHUB_REF_NAME?.slice(1)
const repository = process.env.GITHUB_REPOSITORY?.toLowerCase()
const commit = process.env.GITHUB_SHA
assert.equal(repository, "brano-san/syntra")
assert.match(process.env.GITHUB_REF_NAME, /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/)
assert.match(commit, /^[a-f0-9]{64}$/)
const notes = readFileSync("docs/releases/" + version + ".md", "utf8").replaceAll("\r\n", "\n").trim()
assert(notes.length > 0 && Buffer.byteLength(notes) < 128 * 1024)
const archives = ["windows.zip", "linux.tar.gz"].map(platform => {
    const name = "syntra-" + version + "-x86_64-" + platform
    const bytes = readFileSync("packages/" + name)
    const size = bytes.length
    assert(size > 0 && size <= 64 * 1024 * 1024)
    return { name, size, sha256: createHash("sha256").update(bytes).digest("hex") }
})
const payload = Buffer.from(JSON.stringify({ schema: "syntra-update-v1", repository, commit, version, notes, archives }))
const raw = Buffer.from(readFileSync("assets/update.pub", "utf8").trim(), "base64")
assert.equal(raw.length, 32)
const publicKey = createPublicKey({ format: "jwk", key: { kty: "OKP", crv: "Ed25519", x: raw.toString("base64url") } })
const output = "packages/latest.json"
if (process.argv[2] === "sign") {
    const secret = process.env.SYNTRA_UPDATE_KEY
    if (!secret) throw Error("Missing SYNTRA_UPDATE_KEY")
    const key = createPrivateKey({ key: Buffer.from(secret, "base64"), format: "der", type: "pkcs8" })
    if (!createPublicKey(key).equals(publicKey)) throw Error("Unexpected Syntra signing key")
    const signature = sign(null, payload, key).toString("base64")
    writeFileSync(output, JSON.stringify({ payload: payload.toString("base64"), signature }) + "\n", { flag: "wx" })
} else {
    assert.equal(process.argv[2], "verify")
}
const envelope = JSON.parse(readFileSync(output, "utf8"))
assert.equal(envelope.payload, payload.toString("base64"))
assert(verify(null, payload, publicKey, Buffer.from(envelope.signature, "base64")))
