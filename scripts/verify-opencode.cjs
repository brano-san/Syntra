const fs=require("node:fs"),path=require("node:path"),http=require("node:http"),cp=require("node:child_process")
const base=require("node:os").tmpdir(), binary=path.resolve(process.env.SYNTRA_OPENCODE_TEST_EXE)
const test=path.resolve(process.argv[2])
const root=fs.mkdtempSync(path.join(base,"syntra-local-"))
const workspace=path.resolve(root,"work")
fs.mkdirSync(workspace)
const env={SystemRoot:process.env.SystemRoot,PATH:process.env.PATH,HOME:root,USERPROFILE:root,TEMP:root,TMP:root,APPDATA:root,LOCALAPPDATA:root,OPENCODE_DISABLE_AUTOUPDATE:"true",OPENCODE_DISABLE_FILEWATCHER:"true",OPENCODE_DISABLE_FFF:"true",OPENCODE_DISABLE_MODELS_FETCH:"true",OPENCODE_DISABLE_DEFAULT_PLUGINS:"true",OPENCODE_DISABLE_LSP_DOWNLOAD:"true",OPENCODE_DISABLE_CLAUDE_CODE:"true",OPENCODE_DISABLE_PROJECT_CONFIG:"true",OPENCODE_DISABLE_PROJECT_INSTRUCTIONS:"true",OPENCODE_DISABLE_EXTERNAL_SKILLS:"true",OPENCODE_DISABLE_SHARE:"true",OPENCODE_DISABLE_TERMINAL_TITLE:"true",BUN_INSTALL_CACHE_DIR:path.join(root,"bun"),HTTP_PROXY:"http://127.0.0.1:1",HTTPS_PROXY:"http://127.0.0.1:1",ALL_PROXY:"http://127.0.0.1:1",NO_PROXY:"localhost,127.0.0.1",npm_config_offline:"true",npm_config_registry:"http://127.0.0.1:1",GIT_CONFIG_NOSYSTEM:"1",GIT_CONFIG_GLOBAL:"NUL"}
for(const k of ["DATA","STATE","CONFIG","CACHE"])env["XDG_"+k+"_HOME"]=path.resolve(root,k)
cp.execFileSync('git',['-c','init.templateDir=','init','-q'],{cwd:workspace,env,windowsHide:true})

let count=0
const calls=[]
const server=http.createServer(async(req,res)=>{
  let data=""
  for await (const chunk of req) data+=chunk
  const body=JSON.parse(data||"{}")
  if(!Array.isArray(body.messages)){res.writeHead(404);res.end();return}
  const msg=[...body.messages].reverse().find(m=>m.role==="user")
  const text=JSON.stringify(msg?.content||"")
  const last=body.messages.at(-1)?.role
  const tools=body.tools?.map(t=>t.function.name)||[]
  let op=(text.match(/(smoke-[a-z]+)/)||[])[1]||"text"
  if(!tools.length||last==="tool")op="text"
  if(op==="smoke-image"&&!msg.content.some?.(p=>p.type==="image_url"&&p.image_url.url.startsWith("data:image/png;base64,"))){
    console.error("Expected an inline PNG")
    process.exit(1)
  }
  calls.push(op)
  console.log("fixture",++count,op,last,"tools",tools.length)
  const id="chatcmpl-"+count, now=Math.floor(Date.now()/1000)
  if(body.stream!==true){
    res.writeHead(200,{"content-type":"application/json"})
    res.end(JSON.stringify({id,object:"chat.completion",created:now,model:"tiny",choices:[{index:0,message:{role:"assistant",content:"Local smoke"},finish_reason:"stop"}],usage:{prompt_tokens:11,completion_tokens:2,total_tokens:13}}))
    return
  }
  res.writeHead(200,{"content-type":"text/event-stream","cache-control":"no-cache"})
  const send=(delta,finish_reason=null)=>res.write("data: "+JSON.stringify({id,object:"chat.completion.chunk",created:now,model:"tiny",choices:[{index:0,delta,finish_reason}],...(finish_reason?{usage:{prompt_tokens:11,completion_tokens:2,total_tokens:13}}:{})})+"\n\n")
  send({role:"assistant"})
  if(["smoke-deny","smoke-write","smoke-question"].includes(op)){
    const name=op==="smoke-question"?"question":"write"
    const args=name==="write"?{path:path.join(root,fs.readdirSync(root).find(s=>s.startsWith("syntra-stage-"))||"work","Orchard",op+".txt"),content:"Syntra smoke\n"}:{questions:[{header:"Format",question:"Which format?",options:[{label:"Plain",description:"Plain text"},{label:"Rich",description:"Formatted"}]}]}
    if(!tools.includes(name))console.log("missing tool",name,tools)
    send({tool_calls:[{index:0,id:"call_"+count,type:"function",function:{name,arguments:JSON.stringify(args)}}]})
    send({},"tool_calls")
  } else {
    const labels={"smoke-stop":"Pending","smoke-resume":"Resumed ","smoke-fork":"Forked ","smoke-image":"Image ","smoke-queued":"Queued "}
    send({content:labels[op]||"Local "})
    await new Promise(r=>{const t=setTimeout(r,op==="smoke-stop"?15000:60);res.on("close",()=>{clearTimeout(t);r()})})
    if(res.destroyed)return
    send({content:"reply ✓"})
    send({},"stop")
  }
  res.end("data: [DONE]\n\n")
})
async function ready() {
  await new Promise(resolve=>server.listen(0,"127.0.0.1",resolve))
  const config={enabled_providers:["syntra"],share:"disabled",model:"syntra/tiny",small_model:"syntra/tiny",provider:{syntra:{npm:"@ai-sdk/openai-compatible",name:"Syntra Test",options:{baseURL:"http://127.0.0.1:"+server.address().port+"/v1",apiKey:"local-test"},models:{tiny:{name:"Tiny",tool_call:true,attachment:true,modalities:{input:["text","image"],output:["text"]},limit:{context:16384,output:512}}}}},lsp:false,formatter:false,agent:{title:{disable:true},summary:{disable:true}}}
  env.OPENCODE_CONFIG_CONTENT=JSON.stringify(config)
  const configDir=path.join(env.XDG_CONFIG_HOME,'opencode')
  fs.mkdirSync(configDir,{recursive:true})
  fs.writeFileSync(path.join(configDir,'opencode.json'),env.OPENCODE_CONFIG_CONTENT,{flag:'wx'})
}
async function run(){
  await ready()
  if(process.argv[2]==="--parallel"){
    try {
      await require("./verify-opencode-parallel.cjs")({binary,root,workspace,env,calls})
    } finally {
      server.closeAllConnections()
      server.close()
    }
    return
  }
  const shots=path.resolve(process.env.SYNTRA_SHOTS||path.join(root,"shots"))
  fs.mkdirSync(shots,{recursive:true})
  console.log("Evidence",shots)
  const p=cp.spawn(test,['--ignored','--exact','native_setup_stream_and_restore','--nocapture'],{cwd:workspace,windowsHide:true,stdio:'inherit',env:{...env,SYNTRA_SHOTS:shots,SYNTRA_OPENCODE_TEST_EXE:binary}})
  p.on('error',err=>{console.error(err.message);process.exit(1)})
  p.on('exit',code=>{
    server.closeAllConnections()
    server.close()
    process.exitCode=code??1
    for(const op of ['hello','deny','write','question','stop','resume','fork','image','queued']){
      if(calls.filter(c=>c==='smoke-'+op).length!==1){
        console.error('Expected exactly one request for',op)
        process.exitCode=1
      }
    }
  })
}
run().catch(e=>{console.error(e.message);process.exit(1)})
