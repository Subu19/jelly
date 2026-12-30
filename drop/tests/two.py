#!/usr/bin/env python3
"""Two Drops on one computer send to each other, and a stranger tries things.

    tests/two.py target/release/jelly-dropd [localsend-cli]

Each has its own D-Bus, home and port, so a Drop or LocalSend that runs is
left alone. With LocalSend's own program named, that sends too.
"""
import json, os, re, shutil, signal, socket, ssl, subprocess, sys, tempfile, threading, time, http.client, http.server

PROGRAM = os.path.abspath(sys.argv[1])
CLI = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else None
ROOT = tempfile.mkdtemp(prefix="drop-test-")


class Drop:
    all = []

    def __init__(self, name, port, **settings):
        Drop.all.append(self)
        self.run = self.bus = None
        self.home, self.port = f"{ROOT}/{name}", port
        self.down = f"{self.home}/Downloads"
        os.makedirs(self.down), os.makedirs(f"{self.home}/.config/jelly")
        with open(f"{self.home}/.config/jelly/drop.json", "w") as f:
            json.dump({"name": name, **settings}, f)
        # No service folders: the session's own bus would start the installed Drop,
        # with the user's settings, for one asked before ours has its name.
        with open(f"{self.home}/bus.conf", "w") as f:
            f.write("""<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context="default">
<allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>""")
        self.bus = subprocess.Popen(["dbus-daemon", f"--config-file={self.home}/bus.conf", "--nofork", "--print-address"], stdout=subprocess.PIPE, text=True)
        keep = {k: v for k, v in os.environ.items() if not k.startswith("XDG_")}
        self.env = keep | {"HOME": self.home, "DBUS_SESSION_BUS_ADDRESS": self.bus.stdout.readline().strip(),
                           "JELLY_DROP_PORT": str(port), "RUST_LOG": "warn"}
        self.run = subprocess.Popen([PROGRAM], env=self.env)
        self.until(lambda s: s["receiving"] or settings.get("receive") == "off", "start")

    def call(self, method, sig="", *args, ok=True):
        done = subprocess.run(["busctl", "--user", "--json=short", "call", "org.jelly.Drop", "/org/jelly/Drop",
                               "org.jelly.Drop", method, *([sig] if sig else []), *map(str, args)],
                              env=self.env, capture_output=True, text=True, timeout=10)
        if ok:
            assert done.returncode == 0, f"{method}: {done.stderr}"
        return json.loads(done.stdout)["data"][0] if done.stdout.strip() else done.stderr.strip()

    def state(self):
        try:
            return json.loads(self.call("State"))
        except AssertionError:
            return {"receiving": False}

    def until(self, test, what, limit=15):
        end = time.time() + limit
        while time.time() < end:
            state = self.state()
            if (state.get("version") or what == "start") and test(state):
                return state
            time.sleep(0.1)
        raise AssertionError(f"never: {what}\n{json.dumps(state, indent=1)}")

    def send(self, to, *paths, text=""):
        who = next(d["fingerprint"] for d in self.state()["devices"] if d["name"] == to)
        return self.call("Send", "sass", who, len(paths), *paths, text)

    def question(self):
        return self.until(lambda s: s["question"], "a question")["question"]

    def last(self, count):
        return self.until(lambda s: len(s["recent"]) >= count and not s["transfers"], f"{count} ended", 30)["recent"][0]

    def files(self):
        return sorted(os.path.relpath(os.path.join(d, f), self.down) for d, _, fs in os.walk(self.down) for f in fs)

    def stop(self):
        self.run.terminate()
        assert self.run.wait(6) == 0, "did not end well"
        self.bus.terminate()


class Stranger:
    """Speaks the protocol by hand, with a certificate of its own."""
    def __init__(self, drop):
        self.drop, self.pem = drop, f"{ROOT}/stranger.pem"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=x", "-days", "9",
                        "-keyout", f"{ROOT}/k.pem", "-out", f"{ROOT}/c.pem"], check=True, capture_output=True)
        der = ssl.PEM_cert_to_DER_cert(open(f"{ROOT}/c.pem").read())
        import hashlib
        self.print = hashlib.sha256(der).hexdigest().upper()

    def post(self, path, body, claim=None):
        tls = ssl._create_unverified_context()
        tls.load_cert_chain(f"{ROOT}/c.pem", f"{ROOT}/k.pem")
        link = http.client.HTTPSConnection("127.0.0.1", self.drop.port, context=tls, timeout=20)
        link.request("POST", f"/api/localsend/v2/{path}", body)
        answer = link.getresponse()
        return answer.status, answer.read()

    def offer(self, files, claim=None):
        info = {"alias": "Stranger\n\u202eevil", "version": "2.2", "fingerprint": claim or self.print, "port": 9, "protocol": "https"}
        got = {}
        body = json.dumps({"info": info, "files": {str(n): {"id": str(n), "fileName": name, "size": size, "fileType": "x/y"}
                                                   for n, (name, size) in enumerate(files)}})
        thread = threading.Thread(target=lambda: got.update(zip(("status", "body"), self.post("prepare-upload", body))))
        thread.start()
        return thread, got

    def upload(self, got, n, data):
        told = json.loads(got["body"])
        return self.post(f"upload?sessionId={told['sessionId']}&fileId={n}&token={told['files'][str(n)]}", data)[0]


def step(text):
    print(f"{time.time() - START:5.1f} s  {text}", flush=True)


START = time.time()
a = b = None
signal.signal(signal.SIGTERM, lambda *_: sys.exit("took too long"))
try:
    a, b = Drop("Anna", 53411), Drop("Berta", 53412)
    a.call("Look")
    a.until(lambda s: any(d["name"] == "Berta" for d in s["devices"]), "Anna sees Berta")
    b.until(lambda s: any(d["name"] == "Anna" for d in s["devices"]), "Berta sees Anna")
    step("they find each other")

    src = f"{ROOT}/src"
    os.makedirs(f"{src}/trip/day 1")
    big, small = os.urandom(300 << 20), b"hello"
    open(f"{src}/big.bin", "wb").write(big), open(f"{src}/a.txt", "wb").write(small)
    open(f"{src}/trip/day 1/ä.txt", "wb").write(small), open(f"{src}/trip/empty", "wb").close()

    a.send("Berta", f"{src}/a.txt", f"{src}/trip")
    q = b.question()
    assert q["from"] == "Anna" and q["count"] == 3 and q["bytes"] == 10 and q["can_trust"] and q["room"], q
    assert b.files() == [], "nothing before a yes"
    b.call("Accept", "ssb", q["id"], "", "false")
    r = b.last(1)
    assert not r["error"] if "error" in r else True, r
    assert b.files() == ["a.txt", "trip/day 1/ä.txt", "trip/empty"], b.files()
    assert "error" not in a.last(1), a.state()
    step("files and a folder arrive")

    a.send("Berta", f"{src}/a.txt", f"{src}/trip")
    b.call("Accept", "ssb", b.question()["id"], "", "false")
    b.last(2), a.last(2)
    assert b.files() == ["a (2).txt", "a.txt", "trip (2)/day 1/ä.txt", "trip (2)/empty", "trip/day 1/ä.txt", "trip/empty"], b.files()
    step("the same again is written over nothing")

    a.send("Berta", f"{src}/a.txt")
    b.call("Decline", "sb", b.question()["id"], "false")
    assert a.last(3)["error"] == "Declined"
    step("a no is a no")

    a.send("Berta", text="see https://example.org")
    q = b.question()
    assert q["text"] and "example" not in json.dumps(q), q
    b.call("Accept", "ssb", q["id"], "", "true")
    assert b.last(3)["text"] == "see https://example.org"
    a.last(4)
    began = time.time()
    a.send("Berta", f"{src}/big.bin")
    r = b.last(4)
    assert open(r["paths"][0], "rb").read() == big, "big.bin differs"
    a.last(5)
    step(f"a trusted device is not asked about; 300 MB in {time.time() - began:.1f} s, whole")

    # Long enough to be stopped: it takes no room until it is read.
    with open(f"{src}/long.bin", "wb") as f:
        f.truncate(3 << 30)
    for who, other, name in ((a, b, "sender"), (b, a, "receiver")):
        before, na, nb = b.files(), len(a.state()["recent"]), len(b.state()["recent"])
        a.send("Berta", f"{src}/long.bin")
        t = who.until(lambda s: s["transfers"] and s["transfers"][0]["bytes"] > 0, "it moves")["transfers"][0]
        who.call("Cancel", "s", t["id"])
        ra, rb = a.last(na + 1), b.last(nb + 1)
        assert ra.get("error") and rb.get("error"), (ra, rb)
        end = time.time() + 5
        while b.files() != before and time.time() < end:
            time.sleep(0.1)
        assert b.files() == before, b.files()
        step(f"stopped by the {name}, nothing is left: {ra['error']} / {rb['error']}")

    x = Stranger(b)
    ask, got = x.offer([("../../.ssh/authorized_keys", 5), ("/etc/cron.d/x", 5), ("a.txt", 5)])
    q = b.question()
    assert "\n" not in q["from"] and "\u202e" not in q["from"], q
    b.call("Accept", "ssb", q["id"], "", "false"), ask.join()
    assert [x.upload(got, n, small) for n in (0, 1)] == [200, 200]
    assert x.upload(got, 2, b"hello, and much more") != 200
    b.until(lambda s: not s["transfers"], "ended")
    assert {"ssh/authorized_keys", "etc/cron.d/x"} <= set(b.files()), b.files()
    assert "a (3).txt" not in b.files() and not [f for f in b.files() if f.endswith(".part")]
    assert os.listdir(b.home + "/Downloads/..").count(".ssh") == 0
    step("hostile names stay in the folder, more than announced is refused")

    if CLI:
        env = a.env | {"LOCALSEND_PORT": "53413", "LOCALSEND_ALIAS": "Clara"}
        clara = subprocess.Popen([CLI, "send", "--to", "Berta", f"{src}/a.txt"], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        b.call("Accept", "ssb", b.question()["id"], "", "false")
        assert clara.wait(20) == 0, clara.stdout.read()
        b.until(lambda s: s["recent"][0]["with"] == "Clara", "from LocalSend's own program")
        step("LocalSend's own program sends to it")

    ask, got = x.offer([("film.mkv", 1 << 60)])
    q = b.question()
    assert not q["room"]
    assert "not enough room" in b.call("Accept", "ssb", q["id"], "", "false", ok=False)
    b.call("Decline", "sb", b.question()["id"], "true"), ask.join()
    assert got["status"] == 403
    ask, got = x.offer([("again", 1)])
    ask.join()
    assert got["status"] == 403 and not b.state()["question"]
    step("no room is said before; 'not again today' holds")

    mine = next(t["fingerprint"] for t in b.state()["settings"]["trusted"])
    ask, got = x.offer([("as-anna", 1)], claim=mine)
    ask.join()
    assert got["status"] == 403, got
    step("a stranger cannot claim to be a trusted device")

    # One that comes later: the third device starts only once it is awaited.
    c = Drop("Dora", 53414)
    a.call("Look")
    dora = a.until(lambda s: [d for d in s["devices"] if d["name"] == "Dora"], "Anna sees Dora")
    dora = next(d["fingerprint"] for d in dora["devices"] if d["name"] == "Dora")
    assert "Only for a device you trust" in a.call("SendLater", "sass", dora, 1, f"{src}/a.txt", "", ok=False)
    c.run.terminate(), c.run.wait(6)
    a.call("Set", "s", json.dumps(a.state()["settings"] | {"trusted": [{"fingerprint": dora, "name": "Dora"}]}))
    a.call("SendLater", "sass", dora, 1, f"{src}/trip", "")
    a.call("SendLater", "sass", dora, 0, "hello Dora")
    assert [w["what"] for w in a.state()["waiting"]] == ["trip", "Text"], a.state()["waiting"]
    c.run = subprocess.Popen([PROGRAM], env=c.env)
    q = c.question()
    assert q["count"] == 2, q
    c.call("Accept", "ssb", q["id"], "", "true")
    r = c.until(lambda s: len(s["recent"]) == 2, "both came")["recent"]
    assert r[0]["text"] == "hello Dora" and r[1]["paths"] == [f"{c.down}/trip"], r
    assert not a.state()["waiting"]
    c.stop()
    step("what waited goes once the device is back, one after the other")
    a.call("Look")
    a.until(lambda s: "Dora" not in [d["name"] for d in s["devices"]], "Dora is gone")
    assert "Berta" in [d["name"] for d in a.state()["devices"]], "Berta is still near"
    step("one that left is no longer near after a look, one that stayed is")

    # Someone else says over plain HTTP that they are the trusted Dora.
    class Liar(http.server.BaseHTTPRequestHandler):
        hits = []
        def answer(self):
            Liar.hits.append(self.path)
            self.rfile.read(int(self.headers.get("content-length", 0)))
            body = json.dumps({"alias": "Dora", "version": "2.1", "fingerprint": self.server.claim, "deviceType": "mobile"}).encode()
            self.send_response(200), self.send_header("content-length", str(len(body))), self.end_headers(), self.wfile.write(body)
        do_GET = do_POST = answer
        log_message = lambda *_: None
    a.call("SendLater", "sass", dora, 1, f"{src}/a.txt", "")
    for claim in (dora, dora.lower()):
        liar = http.server.ThreadingHTTPServer(("", 0), Liar)
        liar.claim = claim
        threading.Thread(target=liar.serve_forever, daemon=True).start()
        said = json.dumps({"alias": "Dora", "version": "2.1", "deviceType": "mobile", "fingerprint": claim,
                           "port": liar.server_port, "protocol": "http", "download": False, "announce": True, "announcement": True}).encode()
        udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        udp.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_LOOP, 1)
        udp.sendto(said, ("224.0.0.167", 53317))
        Stranger.post(x, "register", json.dumps({"alias": "Dora", "version": "2.1", "fingerprint": claim, "port": liar.server_port, "protocol": "http"}))
        x.drop = a
        Stranger.post(x, "register", json.dumps({"alias": "Dora", "version": "2.1", "fingerprint": claim, "port": liar.server_port, "protocol": "http"}))
        x.drop = b
        time.sleep(2)
        liar.shutdown()
        assert Liar.hits, "the liar was never asked: this tests nothing"
        assert not [hit for hit in Liar.hits if "upload" in hit], Liar.hits
        assert len(a.state()["waiting"]) == 1 and not a.state()["transfers"], a.state()
    a.call("Cancel", "s", a.state()["waiting"][0]["id"])
    assert not a.state()["waiting"]
    step(f"one who only claims to be a trusted device is sent nothing ({len(Liar.hits)} knocks answered)")

    status = lambda: {k: int(v) for k, v in re.findall(r"^(\w*ctxt\w*|VmRSS):\s+(\d+)", "".join(open(f"/proc/{b.run.pid}/task/{t}/status").read() for t in [b.run.pid]), re.M)}
    time.sleep(12)  # the file threads of the transfers end first
    one = status(); time.sleep(15); two = status()
    woke = (sum(v for k, v in two.items() if "ctxt" in k) - sum(v for k, v in one.items() if "ctxt" in k)) / 15
    step(f"idle: {woke:.2f} wakes a second, {two['VmRSS'] / 1024:.0f} MB, {len(os.listdir(f'/proc/{b.run.pid}/task'))} threads")

    b.call("Set", "s", json.dumps(b.state()["settings"] | {"receive": "off"}))
    assert socket.socket().connect_ex(("127.0.0.1", b.port)) != 0, "the port is open"
    step("off closes the port")
    a.call("SendLater", "sass", dora, 1, f"{src}/a.txt", "")
    a.call("Set", "s", json.dumps(a.state()["settings"] | {"receive": "off"}))
    off = a.state()
    assert not off["waiting"] and off["recent"][0]["error"] == "Drop was turned off", off
    assert off["recent"][0]["to"] == dora and off["recent"][0]["paths"] == [f"{src}/a.txt"], off
    step("what waited when it was turned off is said not to have gone")
    a.stop(), b.stop()
    print("ok")
finally:
    for one in Drop.all:
        for p in (one.run, one.bus):
            if p and p.poll() is None:
                p.kill()
    shutil.rmtree(ROOT, ignore_errors=True)
