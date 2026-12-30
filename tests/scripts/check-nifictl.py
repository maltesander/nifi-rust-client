#!/usr/bin/env python3
"""End-to-end check of nifictl against the test NiFi. Called by run.sh.

Usage: check-nifictl.py <nifictl binary> <NiFi version>

It uses a temporary HOME, so your own ~/.nifictl is never touched.
"""
import json, os, pathlib, stat, subprocess, sys, tempfile, time, uuid
BIN, VERSION = os.path.abspath(sys.argv[1]), sys.argv[2]
URL = os.environ.get("NIFI_URL", "https://localhost:8443")
CERTS = pathlib.Path(__file__).resolve().parent / "certs"
CA = CERTS / "ca.crt"
home = tempfile.TemporaryDirectory(); tmp = pathlib.Path(home.name); PW = "adminpassword123"
env0 = {"PATH": os.environ["PATH"], "HOME": str(tmp.resolve())}
bad = 0
def run(*a, env=None, inp=None):
    e = dict(env0, NIFI_PASSWORD=PW); e.update(env or {}); e = {k: v for k, v in e.items() if v is not None}
    r = subprocess.run([BIN, *a], env=e, input=inp, capture_output=True, text=True, timeout=90)
    if PW in r.stdout + r.stderr: check("password never printed: " + " ".join(a), False, r)
    return r
def check(name, ok, r=None):
    global bad
    print(("ok    " if ok else "FAIL  ") + name)
    if not ok:
        bad += 1
        if r is not None: print(f"      rc={r.returncode}\n      out={r.stdout[:600]}\n      err={r.stderr[:900]}")
def ok(name, r, cond=lambda r: True): 
    check(name, r.returncode == 0 and cond(r), r); return r
def rc(name, r, code, text=""): check(f"{name} (exit {code})", r.returncode == code and text in r.stderr, r); return r
J = lambda r: json.loads(r.stdout)
def body(d): return ["--body", json.dumps(d)]

(tmp/".nifictl").mkdir(); cfg = tmp/".nifictl/config.toml"
cfg.write_text(f'''current_context = "local"
[[contexts]]
name = "local"
url = "{URL}"
ca_cert_path = "{CA}"
[contexts.auth]
type = "password"
username = "admin"
password_env = "NIFI_PASSWORD"
[[contexts]]
name = "noca"
url = "{URL}"
[contexts.auth]
type = "password"
username = "admin"
password_env = "NIFI_PASSWORD"
''')
# -- login, cache, TLS
r = ok("login", run("login"), lambda r: VERSION in r.stdout + r.stderr)
tok = tmp/".nifictl/tokens/local"
check("token file is 0600", tok.exists() and stat.S_IMODE(tok.stat().st_mode) == 0o600)
token = json.loads(tok.read_text())["token"]
ok("cached token works without a password", run("status", env={"NIFI_PASSWORD": None}))
ok("status", run("status"), lambda r: VERSION in r.stdout)
r = run("--context", "noca", "status"); check("unknown CA is refused with a hint", r.returncode == 1 and "insecure" in r.stderr, r)
r = run("--context", "noca", "--insecure", "status"); ok("--insecure works and warns", r, lambda r: "WARN" in r.stderr)
r = run("login", env={"NIFI_PASSWORD": "wrong-password-1"}); check("wrong password fails with a hint", r.returncode != 0 and "hint" in r.stderr and "wrong-password-1" not in r.stderr, r)
e = json.loads(tok.read_text()); h, p, s = e["token"].split("."); e["token"] = ".".join([h, p, s[::-1]]); tok.write_text(json.dumps(e))
ok("rejected cached token leads to a new login", run("status"))
rc("rejected cached token without a password", run("status", env={"NIFI_PASSWORD": None}), 4, "nifictl login")
ok("login again", run("login"))
# -- output and errors
for f in ("json", "json-compact", "yaml", "raw", "auto"): ok(f"-o {f}", run("-o", f, "flow", "get-about-info"), lambda r: VERSION in r.stdout)
rc("missing processor", run("processors", "get-processor", str(uuid.uuid4())), 6, "404")
r = run("processors", "get-processor", "a/../../flow/about"); check("id with a slash stays one segment", r.returncode == 1 and "Ambiguous URI" in r.stderr, r)
check("'..' as id is refused", run("processors", "get-processor", "..").returncode == 1)
rc("body is not JSON", run("processors", "update-processor", "x", "--body", "{nope"), 1)
check("missing context is an error", run("--context", "nope", "status").returncode in (1, 2))
# -- build a flow: parent > child > grandchild, one service in each, processor in child
def new_pg(parent, name): return J(run("process-groups", "create-process-group", parent, *body({"revision": {"version": 0}, "component": {"name": name}})))["id"]
def new_cs(pg, name): return J(run("process-groups", "create-controller-service", pg, *body({"revision": {"version": 0}, "component": {"name": name, "type": "org.apache.nifi.json.JsonRecordSetWriter"}})))["id"]
def cs_state(i): return J(run("controller-services", "get-controller-service", i))["component"]["state"]
def pg_counts(i):
    g = J(run("process-groups", "get-process-group", i)); return g.get("runningCount"), g.get("stoppedCount"), g.get("invalidCount")
P = new_pg("root", "live-parent"); C = new_pg(P, "live-child"); G = new_pg(C, "live-grandchild")
SP, SC, SG = new_cs(P, "sp"), new_cs(C, "sc"), new_cs(G, "sg")
r = run("process-groups", "create-processor", C, *body({"revision": {"version": 0}, "component": {"name": "gen", "type": "org.apache.nifi.processors.standard.GenerateFlowFile", "config": {"schedulingPeriod": "1 hour", "autoTerminatedRelationships": ["success"]}}}))
ok("create processor", r); PR = J(r)["id"]
# -- waits
ok("enable-services --wait ignores the parent's disabled service", run("ops", "enable-services", C, "--wait", "--wait-timeout", "40s"))
check("child and grandchild services enabled, parent untouched", (cs_state(SP), cs_state(SC), cs_state(SG)) == ("DISABLED", "ENABLED", "ENABLED"))
ok("disable-services --wait", run("ops", "disable-services", C, "--wait", "--yes"))
check("services disabled after wait", (cs_state(SC), cs_state(SG)) == ("DISABLED", "DISABLED"))
ok("start-pg --wait", run("ops", "start-pg", C, "--wait")); check("processor runs", pg_counts(C)[0] == 1)
rc("stop-pg refuses without --yes", run("ops", "stop-pg", C), 1, "--yes"); check("still running", pg_counts(C)[0] == 1)
ok("dry-run sends nothing", run("--dry-run", "ops", "stop-pg", C), lambda r: "DRY RUN" in r.stdout + r.stderr); check("still running after dry-run", pg_counts(C)[0] == 1)
rev = J(run("processors", "get-processor", PR))["revision"]
ok("processors update-run-status --wait", run("processors", "update-run-status", PR, *body({"revision": rev, "state": "STOPPED"}), "--wait"), lambda r: '"STOPPED"' in r.stdout)
r = run("processors", "update-run-status", PR, *body({"revision": {"version": 99}, "state": "RUNNING"})); check(f"stale revision fails (exit {r.returncode})", r.returncode in (1, 7), r)
# -- export, import, replace
snap = tmp/"flow.json"
ok("flow export", run("flow", "export", C, "--output-file", str(snap))); check("export is a snapshot", "flowContents" in json.loads(snap.read_text()))
r = ok("flow import", run("flow", "import", P, str(snap), "--name", "live-copy")); I = J(r)["id"]
ok("start copy", run("ops", "start-pg", I, "--wait"))
ok("replace a running flow", run("flow", "replace", I, str(snap), "--yes"))
ok("start copy again", run("ops", "start-pg", I, "--wait"))
bads = tmp/"bad.json"; bads.write_text("{")
check("bad snapshot fails before stopping", run("flow", "replace", I, str(bads), "--stop-first", "--yes").returncode != 0 and pg_counts(I)[0] == 1)
r = ok("replace --stop-first --dry-run", run("--dry-run", "flow", "replace", I, str(snap), "--stop-first")); check("dry-run left it running", pg_counts(I)[0] == 1)
ok("replace --stop-first", run("flow", "replace", I, str(snap), "--stop-first", "--yes")); 
time.sleep(2); check("running after replace", pg_counts(I)[0] == 1)
# -- async requests and text
pc = J(run("parameter-contexts", "create-parameter-context", *body({"revision": {"version": 0}, "component": {"name": "live-" + uuid.uuid4().hex[:6], "parameters": []}})))
b = {"revision": pc["revision"], "id": pc["id"], "component": {"id": pc["id"], "name": pc["component"]["name"], "parameters": [{"parameter": {"name": "p", "value": "v", "sensitive": False}}]}}
ok("parameter context update --wait", run("parameter-contexts", "submit-parameter-context-update", pc["id"], *body(b), "--wait"), lambda r: J(r)["request"]["complete"] is True)
r = ok("text response", run("site-to-site", "get-site-to-site-details"))
# -- injection and hostile config
for n in ("../x", "a/b", "..", ""): check(f"context name {n!r} is refused", run("--context", n, "status").returncode != 0)
check("bad wait timeout refused", run("ops", "start-pg", C, "--wait", "--wait-timeout", "soon").returncode in (1, 2))
# -- client certificate: a user that may only read the flow
def openssl(*a): subprocess.run(["openssl", *map(str, a)], check=True, capture_output=True, cwd=tmp)
openssl("req", "-newkey", "rsa:2048", "-nodes", "-keyout", "c.key", "-out", "c.csr", "-subj", "/CN=nifictl-test")
openssl("x509", "-req", "-in", "c.csr", "-CA", CA, "-CAkey", CERTS / "ca.key", "-set_serial", uuid.uuid4().int >> 70, "-days", "1", "-out", "c.crt")
pem = tmp / "identity.pem"; pem.touch(0o600); pem.write_text((tmp / "c.crt").read_text() + (tmp / "c.key").read_text())
with cfg.open("a") as f:
    f.write(f'[[contexts]]\nname = "mtls"\nurl = "{URL}"\nca_cert_path = "{CA}"\n[contexts.auth]\ntype = "mtls"\nclient_identity_path = "{pem}"\n')
r = run("--context", "mtls", "status"); check("unknown certificate user is refused", r.returncode in (4, 5), r)
user = J(ok("create certificate user", run("tenants", "create-user", *body({"revision": {"version": 0}, "component": {"identity": "CN=nifictl-test"}}))))
policy = J(ok("read flow policy", run("policies", "get-access-policy-for-resource", "read", "flow")))
members = [{"id": u["id"]} for u in policy["component"]["users"]] + [{"id": user["id"]}]
ok("allow the user to read the flow", run("policies", "update-access-policy", policy["id"], *body({"revision": policy["revision"], "component": {"id": policy["id"], "users": members, "userGroups": policy["component"].get("userGroups") or []}})))
ok("mTLS status", run("--context", "mtls", "status"), lambda r: VERSION in r.stdout)
ok("mTLS login caches nothing", run("--context", "mtls", "login"), lambda r: "nothing was cached" in r.stderr and not (tmp/".nifictl/tokens/mtls").exists())
rc("mTLS user may not read the tenants", run("--context", "mtls", "tenants", "get-users"), 5)
# -- logout
live = json.loads(tok.read_text())["token"]
ok("logout revokes the token", run("logout"), lambda r: "revoked" in r.stderr); check("token file is gone", not tok.exists())
r = run("status", env={"NIFI_PASSWORD": None}); check("no password after logout is an error", r.returncode != 0, r)
rc("revoked token is rejected by NiFi", run("--token", live, "status", env={"NIFI_PASSWORD": None}), 4)
print("FAILURES:", bad); sys.exit(bad > 0)
