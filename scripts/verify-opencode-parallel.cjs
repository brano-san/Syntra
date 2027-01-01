const assert = require("node:assert/strict")
const crypto = require("node:crypto")
const cp = require("node:child_process")
const fs = require("node:fs")
const path = require("node:path")
const { setTimeout: sleep } = require("node:timers/promises")

async function waitFor(read) {
  const end = Date.now() + 30000
  while (Date.now() < end) {
    const value = await read()
    if (value) return value
    await sleep(100)
  }
  throw Error("Timed out waiting for isolated server state " + read.toString().slice(0,120))
}

module.exports = async function parallel({ binary, root, workspace, env, calls }) {
  const second = path.join(root, "other")
  fs.mkdirSync(second)
  const git = (...args) => cp.execFileSync("git", args, { cwd: second, env, windowsHide: true })
  git("-c", "init.templateDir=", "init", "-q")
  git("-c", "user.name=Syntra", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "fixture")
  const password = crypto.randomBytes(24).toString("hex")
  const child = cp.spawn(binary, ["serve", "--hostname", "127.0.0.1", "--port", "0"], {
    cwd: workspace, windowsHide: true, env: { ...env, OPENCODE_SERVER_PASSWORD: password }
  })
  const timer = setTimeout(() => child.kill(), 120000)
  let stream
  try {
    let banner = ""
    child.stderr.resume()
    child.stdout.on("data", bytes => { banner = (banner + bytes).slice(-4096) })
    let failed = false
    child.once("error", () => { failed = true })
    const origin = await waitFor(() => {
      if (failed || child.exitCode !== null) throw Error("CLI failed during startup")
      return banner.match(/http:\/\/127\.0\.0\.1:\d+(?=\s)/)?.[0]
    })
    const authorization = "Basic " + Buffer.from("opencode:" + password).toString("base64")
    const client = directory => async (route, body) => {
      const response = await fetch(origin + "/api" + route, {
        method: body ? "POST" : "GET",
        redirect: "error",
        headers: { authorization, "content-type": "application/json", "x-opencode-directory": encodeURIComponent(directory) },
        body: body && JSON.stringify(body),
        signal: AbortSignal.timeout(25000)
      })
      if (!response.ok) throw Error(route + " HTTP " + response.status)
      return response.status === 204 ? null : response.json()
    }
    const subscribe = async () => {
      const response = await fetch(origin + "/api/event", { headers: { authorization }, redirect: "error", signal: AbortSignal.timeout(90000) })
      assert.match(response.headers.get("content-type") || "", /^text\/event-stream/)
      const reader = response.body.getReader()
      const first = await reader.read()
      assert(!first.done)
      return reader
    }
    const primary = client(workspace)
    const other = client(second)
    const info = await primary("/info")
    assert.equal(info.pid, child.pid)
    const version = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.exec(info.version)
    assert(version && (+version[1] > 2 || +version[1] === 2 && +version[2] >= 7))
    stream = await subscribe()
    const scoped = (route, directory) => route + "?location[directory]=" + encodeURIComponent(directory)
    const ready = async directory => waitFor(async () => (await primary(scoped("/model", directory))).data.some(m => m.id === "tiny" && m.providerID === "syntra" && m.enabled))
    await Promise.all([ready(workspace), ready(second)])
    const permissions = [{ action: "*", resource: "*", effect: "ask" }]
    const create = async (directory, parentID) => (await primary("/session", {permissions, title:"Syntra", location:{directory}, parentID, agent:"build", model:{providerID:"syntra", id:"tiny"}})).data
    const a = await create(workspace)
    const b = await create(workspace)
    const c = await create(second)
    assert.equal(a.projectID,b.projectID)
    assert.notEqual(c.projectID,a.projectID)
    const pathFor = session => "/session/" + session.id
    const prompt = async (s,name) => {
      const id = "msg_syntra_" + name
      const result = await primary(pathFor(s) + "/prompt",{id,text:"smoke-" + name})
      assert.equal(result.data.id,id)
    }
    const completed = s => waitFor(async () => {
      const session = (await primary(pathFor(s))).data
      return session.time.idle >= session.time.busy && session.outcome || !session.time.busy && session.outcome
    })
    await Promise.all([prompt(a,"deny"),prompt(b,"question")])
    const pending = (s,dir=workspace) => primary(scoped("/permission/request",dir)).then(r=>r.data.find(p=>p.sessionID===s.id))
    const question = (dir=workspace) => primary(scoped("/form",dir)).then(r=>r.data.find(p=>p.sessionID===b.id))
    assert.equal((await waitFor(()=>pending(a))).action,"edit")
    const ask = await waitFor(()=>pending(b))
    assert.equal(ask.action,"question")
    await primary(pathFor(b)+"/permission/"+ask.id+"/reply",{decision:"once"})
    const form = await waitFor(()=>question())
    await prompt(c,"stop")
    await waitFor(()=>calls.includes("smoke-stop"))
    assert(!await pending(a,second))
    assert(!await question(second))
    assert((await primary(pathFor(a)+"/interrupt",{})).interrupted)
    assert.equal((await question()).id,form.id)
    assert((await other("/session/active")).data[c.id])
    assert((await other(pathFor(c)+"/interrupt",{})).interrupted)
    await primary(pathFor(b)+"/form/"+form.id+"/reply",{answer:{[form.fields[0].key]:"Plain"}})
    assert.equal(await completed(b),"succeeded")
    assert.equal(await completed(a),"interrupted")
    assert.equal(await completed(c),"interrupted")
    assert(!fs.existsSync(path.join(workspace,"Orchard","smoke-deny.txt")))
    await stream.cancel()
    const sub = await create(workspace,b.id)
    assert.equal(sub.parentID,b.id)
    await prompt(sub,"hello")
    assert.equal(await completed(sub),"succeeded")
    stream=await subscribe()
    const children = async s => (await primary("/session?parentID="+s.id)).data
    assert((await children(b)).some(s=>s.id===sub.id))
    assert(!(await children(a)).some(s=>s.id===sub.id))
    for (const name of ["deny", "question", "stop", "hello"]) assert.equal(calls.filter(s => s === "smoke-" + name).length, 1)
    console.log("PASS concurrent decisions, isolated stops and child recovery after a stream gap")
  } finally {
    clearTimeout(timer)
    child.kill()
    await stream?.cancel().catch(() => {})
  }
}
