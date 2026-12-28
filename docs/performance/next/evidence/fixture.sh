export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
python3 - <<'PY'
import os,subprocess,pathlib
root=pathlib.Path("repo")
root.mkdir()
os.chdir(root)
def git(*args):subprocess.run(["git",*args],check=True)
git('init','-q')
for i in range(5000):
 f=pathlib.Path(f'd{i%50}/{i}.txt')
 f.parent.mkdir(exist_ok=True)
 f.write_text('foo\n'*64)
git('add','.')
git('-c','user.name=Lab','-c','user.email=synthetic@example.invalid','commit','-qm','seed')
for i in range(200):pathlib.Path(f'd{i%50}/{i}.txt').write_text('bar\n'*64)
for i in range(1000):pathlib.Path(f'd{i%50}/new{i}.txt').write_text('new\n'*1024)
PY
