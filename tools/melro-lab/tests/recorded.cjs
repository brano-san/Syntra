const fs=require("node:fs");
const path=require("node:path");
const root=process.argv[2];
const shapes=new Set();
for (const provider of ["claude","codex"]) {
  const dir=path.join(root,provider);
  const files=provider==="claude"?fs.readdirSync(dir).filter(name=>name.endsWith(".jsonl")):["run1.jsonl"];
  for (const file of files) {
    for(const line of fs.readFileSync(path.join(dir,file),"utf8").trim().split(/\r?\n/)){
      const {dir:direction,m}=JSON.parse(line);
      if(direction!=="in")continue;
      const name=m.method || (m.type?[m.type,m.subtype||m.event?.type].filter(Boolean).join("/"):"rpc");
      for(const field of ["","params","params/item","params/turn","params/thread","event","message","request","response","result","result/thread","result/turn","rate_limit_info","params/rateLimits"]){
        const body=field?field.split("/").reduce((o,k)=>o?.[k],m):m;
        if(!body || typeof body!=="object")continue;
        const variant=field==="params/item"?body.type:field==="result"?Object.keys(body)[0]:"";
        shapes.add([name,field||"-",variant||"-",...Object.keys(body)].join(" "));
      }
    }
  }
}
fs.writeFileSync(path.join(__dirname,"recorded.txt"),[...shapes].sort().join("\n")+"\n");
