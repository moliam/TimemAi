"""Offline self-test of the two save-and-connect knobs in agent_api_smoke_lark_mock.py.

1. `LARK_MOCK_SECOND_PROFILE` adds a second local bot to `profile list` with its
   own App ID — the identity the panel displays and the client echoes.
2. `LARK_MOCK_CONSUMER_LOG` appends one ledger line per `event consume` start
   ({profile, pid, fail}); the legacy path (no env) writes no file.
3. `LARK_MOCK_CONSUMER_FAIL_FILE` (re-read per start) makes the NAMED profile's
   consumer exit before printing its ready marker (exit 0, empty stderr), while
   the other profile's consumer still prints it — a CLI that dies at startup,
   the failure injection of the saved-but-disconnected projection.
Run: python3 <this file>.
"""
import json, os, pathlib, subprocess, sys, tempfile, time

mock = str(pathlib.Path(__file__).resolve().parents[1] / 'agent_api_smoke_lark_mock.py')
root = pathlib.Path(tempfile.mkdtemp(prefix='w3-mock-sc-'))
def run(args, env, stdin=None, timeout=5):
    p = subprocess.run(['python3', mock, *args], input=stdin, capture_output=True, text=True, env=env, timeout=timeout)
    return p.returncode, p.stdout, p.stderr

# 1. second profile listed with its own App ID; without the env exactly one bot
env = dict(os.environ, LARK_MOCK_REPLIES=str(root/'r'), LARK_MOCK_SECOND_PROFILE='w3-second')
code, out, _ = run(['profile', 'list'], env)
rows = json.loads(out)
assert [(r['name'], r['appId']) for r in rows] == [('smoke-profile', 'cli_smoke'), ('w3-second', 'cli_second')], rows
code, out, _ = run(['profile', 'list'], dict(os.environ, LARK_MOCK_REPLIES=str(root/'r')))
assert [r['name'] for r in json.loads(out)] == ['smoke-profile'], 'legacy: one bot'

# 2 + 3. consumer ledger and the failure knob
ledger, fail_file, live = root/'ledger.ndjson', root/'fail', root/'live.ndjson'
live.write_text('')
env = dict(os.environ, LARK_MOCK_REPLIES=str(root/'r'), LARK_MOCK_MANAGED_EVENTS_LIVE=str(live),
           LARK_MOCK_SECOND_PROFILE='w3-second', LARK_MOCK_CONSUMER_LOG=str(ledger), LARK_MOCK_CONSUMER_FAIL_FILE=str(fail_file))
def consume(profile):
    # A consumer prints its ready marker on stderr and then tails stdin; close stdin so it ends.
    p = subprocess.Popen(['python3', mock, '--profile', profile, 'event', 'consume', 'im.message.receive_v1', '--as', 'bot'],
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
    try:
        _, err = p.communicate(input='', timeout=5)
    except subprocess.TimeoutExpired:
        p.kill(); raise
    return p.returncode, err
consume('smoke-profile')
rc, err = consume('w3-second')
assert err.startswith('[event] ready event_key=im.message.receive_v1'), ('healthy consumer prints its ready marker', err)
# Flip the knob while "the Host runs": the file is read per consumer start.
fail_file.write_text('w3-second\n')
rc, err = consume('w3-second')
assert (rc, err) == (0, ''), ('failing consumer: exit 0 before any ready marker', rc, err)
rc, err = consume('smoke-profile')
assert err.startswith('[event] ready'), ('the other profile is unaffected', err)
fail_file.unlink()
rc, err = consume('w3-second')
assert err.startswith('[event] ready'), ('cleared knob: healthy again', err)
lines = [json.loads(l) for l in ledger.read_text().splitlines() if l.strip()]
assert [(l['profile'], l['fail']) for l in lines] == [('smoke-profile', False), ('w3-second', False), ('w3-second', True), ('smoke-profile', False), ('w3-second', False)], lines
assert all(isinstance(l['pid'], int) and l['pid'] > 0 for l in lines), lines
# 4. extra bots from a JSON map, re-read per call (five valid names for the connect limit)
extra = root/'extra.json'
env3 = dict(env, LARK_MOCK_EXTRA_PROFILES=str(extra))
code, out, _ = run(['profile', 'list'], env3)
assert len(json.loads(out)) == 2, 'no file: the two base bots only'
extra.write_text(json.dumps({f'w3-p{i}': f'cli_w3_p{i}' for i in range(1, 6)}))
code, out, _ = run(['profile', 'list'], env3)
names = {r['name']: r['appId'] for r in json.loads(out)}
assert [names.get(f'w3-p{i}') for i in range(1, 6)] == [f'cli_w3_p{i}' for i in range(1, 6)], names
assert names['smoke-profile'] == 'cli_smoke' and names['w3-second'] == 'cli_second'
# 5. per-target ready gate: the named profile's consumer stays alive without a ready marker until released
gate = root/'gate'
env_gate = dict(env, LARK_MOCK_READY_GATE_FILE=str(gate))
gate.write_text('w3-second\n')
def consume_gated(profile, release_after=None):
    p = subprocess.Popen(['python3', mock, '--profile', profile, 'event', 'consume', 'im.message.receive_v1', '--as', 'bot'],
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env_gate)
    if release_after is not None:
        time.sleep(release_after)
        alive = p.poll() is None
        gate.write_text('')   # release (no longer names the profile)
    else:
        alive = None
    try:
        _, err = p.communicate(input='', timeout=10)
    except subprocess.TimeoutExpired:
        p.kill(); raise
    return p.returncode, err, alive
rc, err, alive = consume_gated('w3-second', release_after=0.6)
assert alive and err.startswith('[event] ready'), ('gated consumer waits alive, then prints ready after release', alive, err)
gate.write_text('w3-second\n')
rc, err, _ = consume_gated('smoke-profile')
assert err.startswith('[event] ready'), ('a different profile is not gated', err)
gate.write_text('')
rc, err, _ = consume_gated('w3-second')
assert err.startswith('[event] ready'), ('an empty gate holds nobody', err)
gate.write_text('w3-second\n')
p = subprocess.Popen(['python3', mock, '--profile', 'w3-second', 'event', 'consume', 'im.message.receive_v1', '--as', 'bot'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env_gate)
time.sleep(0.8)
assert p.poll() is None, 'held consumer is still alive (no exit, no timeout)'
p.kill(); p.communicate()
gate.unlink()
# No ledger without the opt-in env: the legacy scenarios write no file.
env2 = dict(env); env2.pop('LARK_MOCK_CONSUMER_LOG')
before = len(ledger.read_text().splitlines())
r = subprocess.run(['python3', mock, '--profile', 'smoke-profile', 'event', 'consume', 'im.message.receive_v1', '--as', 'bot'], input='', capture_output=True, text=True, env=env2, timeout=5)
assert r.stderr.startswith('[event] ready'), ('healthy without the ledger env', r.stderr)
assert len(ledger.read_text().splitlines()) == before, 'ledger only grows when opted in'
import shutil; shutil.rmtree(root, ignore_errors=True)
print('MOCK SAVE-AND-CONNECT KNOBS PASS: second bot listed with App ID; one ledger line per consumer start; named-profile consumer exits before its ready marker, others unaffected; extra bots from a JSON map; per-target ready gate holds a consumer alive without its marker until released; no ledger without opt-in')
