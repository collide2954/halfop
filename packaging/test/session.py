"""Use the installed package as a person does, in a session of systemd.

The test types into the real window, and a second person watches from the other side of a real IRC server.
"""

import json
import os
import queue
import re
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

HOME = Path.home()
RUNTIME = Path(os.environ["XDG_RUNTIME_DIR"])
OUT = Path(sys.argv[1])
DISPLAY = ":9"
LIMIT = 30

SERVER = """
[Global]
Name = irc.test.net
Info = Test
Listen = 127.0.0.1,::1
Ports = 6667
[Limits]
MaxConnectionsIP = 0
MaxPenaltyTime = 0
[Options]
DNS = no
Ident = no
PAM = no
[SSL]
CertFile = /etc/halfop-test.pem
KeyFile = /etc/halfop-test.key
Ports = 6697
"""


def step(text):
    print(f"ok    {text}", flush=True)


def fail(text):
    subprocess.run(["import", "-display", DISPLAY, "-window", "root", OUT / "failure.png"], check=False)
    sys.exit(f"FAIL  {text}")


def wait(condition, what):
    end = time.monotonic() + LIMIT
    while time.monotonic() < end:
        if result := condition():
            return result
        time.sleep(0.1)
    fail(what)


def run(*command, **options):
    return subprocess.run(command, check=True, capture_output=True, text=True, **options).stdout.strip()


def unit(verb):
    return subprocess.run(["systemctl", "--user", verb, "halfop.service"], capture_output=True, text=True).stdout.strip()


def log_in():
    """Starts the graphical session, as GNOME does at a login."""
    units = HOME / ".config/systemd/user"
    units.mkdir(parents=True, exist_ok=True)
    (units / "test-session.target").write_text("[Unit]\nBindsTo=graphical-session.target\n")
    # The desktop portal keeps the graphical session alive, so GNOME ends it with a conflict.
    names = "test-session.target graphical-session.target"
    shutdown = f"[Unit]\nDefaultDependencies=no\nStopWhenUnneeded=yes\nConflicts={names}\nAfter={names}\n"
    (units / "test-shutdown.target").write_text(shutdown)
    run("systemctl", "--user", "daemon-reload")
    run("systemctl", "--user", "start", "test-session.target")


def log_out():
    run("systemctl", "--user", "start", "test-shutdown.target")


def open_keyring():
    """Opens the keyring of the system, as the password does at a login."""
    command = ["/usr/libexec/oo7-daemon", "--login"]
    if not Path(command[0]).exists():
        command = ["gnome-keyring-daemon", "--foreground", "--unlock", "--components=secrets"]
    keyring = subprocess.Popen(command, stdin=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    keyring.stdin.write("test")
    keyring.stdin.close()
    bus = ["busctl", "--user", "status", "org.freedesktop.secrets"]
    wait(lambda: subprocess.run(bus, capture_output=True).returncode == 0, "the keyring does not start")
    run("secret-tool", "store", "--label=test", "halfop-test", "yes", input="secret", timeout=LIMIT)
    assert run("secret-tool", "lookup", "halfop-test", "yes", timeout=LIMIT) == "secret"
    step("the system has a keyring for passwords")
    return keyring


def start_server():
    (HOME / "ngircd.conf").write_text(SERVER)
    server = subprocess.Popen(["ngircd", "-n", "-f", HOME / "ngircd.conf"], stdout=subprocess.DEVNULL)

    def answers():
        try:
            socket.create_connection(("127.0.0.1", 6697), 1).close()
            return True
        except OSError:
            return False

    wait(answers, "the IRC server does not start")
    return server


class Person:
    """Someone else in the channel."""

    def __init__(self, nick):
        self.nick = nick
        self.lines = queue.Queue()
        self.socket = socket.create_connection(("127.0.0.1", 6667))
        threading.Thread(target=self.read, daemon=True).start()
        self.send(f"NICK {nick}", f"USER {nick} 0 * :{nick}")
        self.wait(r" 001 ")
        self.send("JOIN #fedora")
        self.wait(r" 366 ")

    def read(self):
        for line in self.socket.makefile(encoding="utf-8", errors="replace"):
            if line.startswith("PING"):
                self.send(line.strip().replace("PING", "PONG", 1))
            self.lines.put(line.strip())
        self.lines.put(None)

    def send(self, *lines):
        self.socket.sendall("".join(f"{line}\r\n" for line in lines).encode())

    def say(self, text):
        self.send(f"PRIVMSG #fedora :{text}")

    def wait(self, pattern):
        end = time.monotonic() + LIMIT
        while (left := end - time.monotonic()) > 0:
            try:
                line = self.lines.get(timeout=left)
            except queue.Empty:
                break
            if line is None:
                fail(f"the server closed the connection of {self.nick}")
            if re.search(pattern, line):
                return line
        fail(f"{self.nick} waits for {pattern}")


class Window:
    def __init__(self):
        environment = os.environ | {"DISPLAY": DISPLAY, "GDK_BACKEND": "x11", "GSK_RENDERER": "cairo"}
        self.program = subprocess.Popen(["halfop"], env=environment)
        self.id = wait(self.find, "the window does not open").splitlines()[-1]
        self.tool("windowfocus", self.id)
        time.sleep(1)

    @staticmethod
    def tool(*arguments):
        result = subprocess.run(
            ["xdotool", *arguments], env=os.environ | {"DISPLAY": DISPLAY}, capture_output=True, text=True
        )
        time.sleep(0.3)
        return result.stdout.strip()

    def find(self):
        return self.tool("search", "--onlyvisible", "--name", "Halfop$")

    def keys(self, *keys):
        self.tool("key", *keys)

    def type(self, text):
        self.tool("type", "--delay", "20", text)

    def picture(self, name):
        time.sleep(1)
        run("import", "-display", DISPLAY, "-window", self.id, OUT / f"{name}.png")

    def ended(self):
        return wait(lambda: self.program.poll() is not None, "the window does not close")


def talk(answer, version, *requests):
    with socket.socket(socket.AF_UNIX) as link:
        link.settimeout(LIMIT)
        link.connect(str(RUNTIME / "halfop/socket"))
        for request in ({"hello": {"version": version}}, *requests):
            link.sendall(f"{json.dumps(request)}\n".encode())
        for line in link.makefile(encoding="utf-8"):
            notice = json.loads(line)
            if answer in notice:
                return notice[answer]
    fail(f"the background part does not send {answer}")


def ask(answer, *requests):
    """Asks the background part itself, as a window does."""
    # A window of another version gets the right number before its connection ends.
    version = talk("hello", 0)["version"]
    return talk(answer, version, *requests)


def stored():
    """The texts in the channel."""
    request = {"network": "localhost", "chat": "#fedora", "before": None, "limit": 100}
    return [line["text"] for line in ask("history", {"history": request})["lines"] if line["text"]]


def unread():
    chats = [chat for network in ask("networks")["networks"] for chat in network["chats"]]
    return next(chat["unread"] for chat in chats if chat["name"] == "#fedora")


def test():
    step(f"the system is {run('sh', '-c', '. /etc/os-release; echo $PRETTY_NAME')}")
    display = subprocess.Popen(["Xvfb", DISPLAY, "-screen", "0", "1300x900x24", "-noreset"], stderr=subprocess.DEVNULL)
    keyring = open_keyring()
    server = start_server()
    beth = Person("beth")
    log_in()

    window = Window()
    window.picture("1-form")
    # The list of networks closes first, because a key that comes earlier does not reach the next field.
    window.keys("space", "End", "Return")
    window.keys("Tab")
    window.type("localhost")
    window.keys("Tab", "ctrl+a")
    window.type("ada")
    window.keys("Tab")
    window.type("fedora")
    window.picture("2-filled")
    window.keys("Return")
    beth.wait(r"^:ada!\S+ JOIN :?#fedora")
    step("the form connects over TLS and joins the channel")
    assert unit("is-active") == "active", unit("status")
    assert wait(lambda: unit("is-enabled") == "enabled", "the background part does not start with the next login")
    step("the background part belongs to systemd, and starts with the next login")

    beth.say("does it work?")
    wait(lambda: "does it work?" in stored(), "the message is not stored")
    window.type("yes, it does")
    window.keys("Return")
    beth.wait(r"^:ada!\S+ PRIVMSG #fedora :yes, it does")
    window.picture("3-chat")
    window.keys("ctrl+w")
    window.ended()
    assert unit("is-active") == "active"
    beth.say("are you still there, ada?")
    wait(lambda: "are you still there, ada?" in stored(), "a message is lost while the window is closed")
    step("the connection stays open while the window is closed")

    window = Window()
    window.picture("4-reopened")
    assert stored()[-3:] == ["does it work?", "yes, it does", "are you still there, ada?"], stored()
    step("the window opens again with all messages")

    server.terminate()
    server.wait()
    window.picture("5-lost")
    server = start_server()
    beth = Person("beth")
    beth.wait(r"^:ada!\S+ JOIN :?#fedora")
    step("the connection returns after the server was away")

    window.keys("ctrl+w")
    window.ended()
    for number in range(60):
        beth.say(f"line {number} of a long talk")
    wait(lambda: unread() == 60, "the messages do not count as unread")
    window = Window()
    wait(lambda: 0 < unread() < 60, "the window does not open at the first new message")
    window.picture("6-unread")
    left = unread()
    beth.say("one more")
    wait(lambda: unread() == left + 1, "a message counts as read before it is visible")
    window.keys("End")
    wait(lambda: unread() == 0, "the end of the chat does not count as read")
    step("only visible messages count as read")

    memory = int(run("systemctl", "--user", "show", "--value", "--property", "MemoryCurrent", "halfop.service"))
    assert memory < 100_000_000, memory
    step(f"the background part uses {memory / 1e6:.0f} MB")

    window.keys("ctrl+q")
    window.ended()
    log_out()
    beth.wait(r"^:ada!\S+ QUIT")
    wait(lambda: unit("is-active") == "inactive", "the background part outlives the session")
    step("a logout ends the background part")
    log_in()
    beth.wait(r"^:ada!\S+ JOIN :?#fedora")
    step("a login starts the background part without a window")

    window = Window()
    window.keys("F10", "q")
    window.ended()
    beth.wait(r"^:ada!\S+ QUIT")
    wait(lambda: unit("is-active") == "inactive", "the background part does not end")
    assert "Restart" not in unit("status"), unit("status")
    step("Quit and Disconnect ends both parts")

    journal = run("journalctl", "--user", "--unit", "halfop.service", "--output", "cat")
    assert "localhost: online" in journal, journal
    assert "does it work?" not in journal and "still there" not in journal, "the journal has messages"
    step("the journal has the connections and no messages")
    server.terminate()
    keyring.terminate()
    display.terminate()


test()
