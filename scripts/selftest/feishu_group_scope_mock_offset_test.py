"""Offline self-test of the live-tail stream position in agent_api_smoke_lark_mock.py.

Consumer 1 emits m1,m2 and persists its emitted offset; m3 is appended while
nobody listens; consumer 2 (reconnect) must deliver m3 and m4 and never replay
m1,m2; consumer 3 with nothing new must emit nothing. Run: python3 <this file>.
"""
import json, os, subprocess, time, pathlib, select, sys
import tempfile
root = pathlib.Path(tempfile.mkdtemp(prefix='w3-mock-offset-'))
mock = str(pathlib.Path(__file__).resolve().parents[1] / 'agent_api_smoke_lark_mock.py')

live = root/'live.ndjson'
stop = root/'replies.stop'
live.write_text('')
env = dict(os.environ, LARK_MOCK_REPLIES=str(root/'replies'), LARK_MOCK_MANAGED_STOP=str(stop), LARK_MOCK_MANAGED_EVENTS_LIVE=str(live))
def spawn_consumer():
    if stop.exists(): stop.unlink()   # the Host removes the previous stop marker before starting a new listener
    return subprocess.Popen(['python3', mock, '--profile', 'smoke-profile', 'event', 'consume', 'im.message.receive_v1', '--as', 'bot'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, text=True)
def wait_ready(tag):
    for _ in range(100):
        if (root/'replies.listener').exists():
            (root/'replies.listener').unlink(); return
        time.sleep(0.05)
    raise SystemExit(f'listener not ready ({tag})')
def emit(fields):
    with live.open('a') as f: f.write(json.dumps({'type':'im.message.receive_v1', **fields})+'\n')
def collect(p, quiet=0.4, limit=5.0):
    # Raw fd reads split on newline (TextIOWrapper would pre-buffer lines and
    # hide them from select). Read until the stream is quiet for `quiet` s.
    import os as _os
    fd=p.stdout.fileno(); out=[]; start=time.time(); last=time.time(); buf=b""
    while time.time()-start<limit:
        r,_,_=select.select([fd],[],[],0.05)
        if r:
            chunk=_os.read(fd, 65536)
            if not chunk: break
            buf+=chunk; last=time.time()
            while b"\n" in buf:
                line,buf=buf.split(b"\n",1)
                if line.strip(): out.append(line.decode().strip())
        if time.time()-last>=quiet: break
    return out
def ids(out): return [json.loads(l)['message_id'] for l in out if l.startswith('{')]
def stop_consumer(p, seconds=0.6):
    stop.write_text('stop')
    try: p.wait(timeout=5)
    except subprocess.TimeoutExpired: p.kill(); raise
    p.stdin.close()
c1=spawn_consumer(); wait_ready('c1')
emit({'message_id':'m1'}); emit({'message_id':'m2'})
out1=collect(c1, 0.5); stop_consumer(c1)
off1=(root/'live.ndjson.offset').read_text()
emit({'message_id':'m3'})                                  # appended while nobody listens
c2=spawn_consumer(); wait_ready('c2')
first=collect(c2, 0.4)
assert ids(first)==['m3'], ('between-consumer event must be delivered on reconnect', first)
emit({'message_id':'m4'})
out2=collect(c2, 0.4); stop_consumer(c2)
c3=spawn_consumer(); wait_ready('c3'); out3=collect(c3, 0.4); stop_consumer(c3)
print('offset after c1:', off1, '| c1:', ids(out1), '| c2:', ids(first+out2), '| c3:', ids(out3))
assert ids(out1)==['m1','m2'], ids(out1)
assert ids(first+out2)==['m3','m4'], ids(first+out2)
assert ids(out3)==[], ('no replay on a third consumer', out3)
print('MOCK OFFSET/RESTART TEST PASS: no replay, between-consumer events delivered, fresh consumer emits nothing old')
import shutil; shutil.rmtree(root, ignore_errors=True)
