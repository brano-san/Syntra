import re,collections,subprocess,pathlib,zipfile,glob,struct,hashlib
t=collections.Counter()
by_loc={}
for line in subprocess.check_output(['nm','-SC','--defined-only','unstripped'], text=True).splitlines():
 s=line.split(maxsplit=3)
 if len(s)!=4 or s[2] not in ('T','t'): continue
 addr,n,key=int(s[0],16),int(s[1],16),s[-1]
 if addr in by_loc: continue
 by_loc[addr]=n
 crate=re.match(r'(?:<+)?([a-zA-Z0-9_]+)::',key)
 t[crate[1] if crate else 'C/other']+=n
print(t.most_common(26)); print({k:v for k,v in t.items() if k.startswith('syntra') or k in ('vte','vt100','unicode_width','base64','miniz_oxide','libloading','hashbrown','foldhash')})
print(sum(t.values()))
