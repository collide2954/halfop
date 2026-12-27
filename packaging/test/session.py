"""Use the installed package as a person does, in a session of systemd.

The test types into the real window, and a second person watches from the other side of a real IRC server.
"""

import json
import os
import queue
import re
import signal
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

from gi.repository import Gio, GLib

HOME = Path.home()
SETTINGS = HOME / ".config/halfop/settings.toml"
RUNTIME = Path(os.environ["XDG_RUNTIME_DIR"])
OUT = Path(sys.argv[1])
DISPLAY = ":9"
SCREEN = {"DISPLAY": DISPLAY, "GDK_BACKEND": "x11", "GSK_RENDERER": "cairo"}
LIMIT = 30
# Nobody has this address and this name.
FORBIDDEN = ["198.51.100.7", "forbidden.test"]
# The title of the notification after the last crash.
STOPPED = "Halfop stopped"
# The title of the notification after a crash of the window.
CRASHED = "The Halfop window crashed"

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

NOTIFICATIONS = "org.freedesktop.Notifications"
DESKTOP = f"""
<node>
  <interface name="{NOTIFICATIONS}">
    <method name="Notify">
      <arg direction="in" name="app" type="s"/>
      <arg direction="in" name="replaces" type="u"/>
      <arg direction="in" name="icon" type="s"/>
      <arg direction="in" name="title" type="s"/>
      <arg direction="in" name="body" type="s"/>
      <arg direction="in" name="actions" type="as"/>
      <arg direction="in" name="hints" type="a{{sv}}"/>
      <arg direction="in" name="timeout" type="i"/>
      <arg direction="out" name="id" type="u"/>
    </method>
    <method name="CloseNotification">
      <arg direction="in" name="id" type="u"/>
    </method>
  </interface>
</node>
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


def unit(verb, name="halfop.service"):
    return subprocess.run(["systemctl", "--user", verb, name], capture_output=True, text=True).stdout.strip()


def value(name):
    """What systemd knows about the background part."""
    return run("systemctl", "--user", "show", "--value", "--property", name, "halfop.service")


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
    run("systemctl", "--user", "set-environment", *(f"{name}={value}" for name, value in SCREEN.items()))
    run("systemctl", "--user", "start", "test-session.target")


def log_out():
    run("systemctl", "--user", "start", "test-shutdown.target")


def contacts():
    """Whom the programs of the user contacted, apart from the IRC server. `contacts.py` notes that."""
    with socket.socket(socket.AF_UNIX) as link:
        link.connect("/run/contacts")
        return json.loads(link.makefile(encoding="utf-8").read())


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


class Desktop:
    """Takes the notifications, and clicks on them."""

    def __init__(self):
        self.titles = []
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        self.path = f"/{NOTIFICATIONS.replace('.', '/')}"
        interface = Gio.DBusNodeInfo.new_for_xml(DESKTOP).interfaces[0]
        self.bus.register_object(self.path, interface, self.answer, None, None)
        Gio.bus_own_name_on_connection(self.bus, NOTIFICATIONS, Gio.BusNameOwnerFlags.NONE, None, None)
        threading.Thread(target=GLib.MainLoop().run, daemon=True).start()

    def answer(self, _bus, _sender, _path, _interface, method, arguments, invocation):
        if method == "Notify":
            # The number of a notification is its place in the list.
            self.titles.append(arguments[3])
            invocation.return_value(GLib.Variant("(u)", [len(self.titles)]))
        else:
            invocation.return_value(None)

    def click(self, title):
        number = self.titles.index(title) + 1
        for name, value in (("ActivationToken", "test"), ("ActionInvoked", "default")):
            self.bus.emit_signal(None, self.path, NOTIFICATIONS, name, GLib.Variant("(us)", [number, value]))


class Window:
    def __init__(self, is_open=False):
        self.program = None if is_open else subprocess.Popen(["halfop"], env=os.environ | SCREEN)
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

    def title(self):
        return self.tool("getwindowname", self.id)

    def end(self, number):
        """Ends the program with a signal."""
        os.kill(int(self.tool("getwindowpid", self.id)), number)
        self.ended()

    def crash(self, desktop):
        """Ends the program as a mistake in it does."""
        desktop.titles.clear()
        self.end(signal.SIGABRT)
        wait(lambda: CRASHED in desktop.titles, "no notification after a crash of the window")

    def ended(self):
        if self.program:
            wait(lambda: self.program.poll() is not None, "the window does not close")
        wait(lambda: not self.find(), "the window does not close")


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


def test_window_crashes(beth, desktop):
    desktop.titles.clear()
    window = Window()
    window.keys("ctrl+w")
    window.ended()
    for number in (signal.SIGTERM, signal.SIGKILL):
        Window().end(number)
    time.sleep(2)
    assert CRASHED not in desktop.titles, "a window without a mistake has a notification"
    step("a window that somebody closes or stops makes no notification")

    window = Window()
    assert window.title() == "#fedora – Halfop", window.title()
    window.type("half a sentence")
    # The draft goes to the disk after a second.
    time.sleep(2)
    window.crash(desktop)
    beth.say("your window is gone")
    desktop.click(CRASHED)
    window = Window(is_open=True)
    # This greets the background part as a window does, and that removes the notification.
    wait(lambda: "your window is gone" in stored(), "the crash of the window ends the connection")
    window.picture("8-window-crashed")
    window.type(" is here")
    window.keys("Return")
    beth.wait(r"^:ada!\S+ PRIVMSG #fedora :half a sentence is here")
    step("after a crash of the window, a click opens it with its chat and its draft")

    window.crash(desktop)
    window = Window()
    assert window.title() == "#fedora – Halfop", window.title()
    window.crash(desktop)
    window = Window()
    window.picture("8-without-chat")
    assert window.title() == "Halfop", window.title()
    window.keys("alt+Down", "alt+Down")
    assert window.title() == "#fedora – Halfop", window.title()
    window.keys("ctrl+w")
    window.ended()
    step("after three crashes in a row, the window opens without a chat")

    reports = [path.read_text() for path in (HOME / ".local/state/halfop/crashes").glob("*-window-*.txt")]
    assert len(reports) == 3 and all("SIGABRT" in report for report in reports), reports
    for text in ("#fedora", "localhost", "ada", "sentence"):
        assert not any(text in report for report in reports), reports
    step("each crash has a report without private data")


def crash(beth):
    """Ends the background part in the middle of its work."""
    os.kill(int(value("MainPID")), signal.SIGKILL)
    beth.wait(r"^:ada!\S+ QUIT")


def crash_until_it_stays_off(beth, desktop, crashes=0):
    desktop.titles.clear()
    for number in range(crashes + 1, 5):
        crash(beth)
        beth.wait(r"^:ada!\S+ JOIN :?#fedora")
        assert value("NRestarts") == str(number), unit("status")
    assert STOPPED not in desktop.titles, "the notification comes before the last crash"
    crash(beth)
    wait(lambda: STOPPED in desktop.titles, "no notification after five crashes")
    # An open window looks for the background part each second.
    time.sleep(3)
    assert unit("is-active") == "failed", unit("status")
    assert desktop.titles.count(STOPPED) == 1, desktop.titles


def test_crashes(beth, desktop):
    window = Window()
    beth.wait(r"^:ada!\S+ JOIN :?#fedora")
    crash(beth)
    beth.wait(r"^:ada!\S+ JOIN :?#fedora")
    time.sleep(3)
    # A start by the window would set this back to 0.
    assert value("NRestarts") == "1", unit("status")
    window.picture("8-crashed")
    window.type("that was short")
    window.keys("Return")
    beth.wait(r"^:ada!\S+ PRIVMSG #fedora :that was short")
    step("the background part returns after a crash, and the open window finds it")

    crash_until_it_stays_off(beth, desktop, crashes=1)
    window.picture("9-stopped")
    step("after five crashes, it stays off with one notification, also with an open window")
    desktop.click(STOPPED)
    beth.wait(r"^:ada!\S+ JOIN :?#fedora")
    wait(lambda: unit("is-active", "halfop-crashed.service") == "inactive", "the notification stays")
    step("a click on the notification starts it again")
    window.keys("ctrl+w")
    window.ended()

    crash_until_it_stays_off(beth, desktop)
    desktop.click(STOPPED)
    window = Window(is_open=True)
    beth.wait(r"^:ada!\S+ JOIN :?#fedora")
    window.picture("10-clicked")
    step("without a window, the click opens one")
    return window


def test_licenses():
    # The window reads this file for its About dialog.
    licenses = Path("/usr/share/licenses/halfop/LICENSE.dependencies").read_text()
    assert "gtk4 v" in licenses and "rustls v" in licenses, licenses
    step("the package has the licenses of all libraries")


def test_contacts():
    """All steps before this one must have contacted nobody else."""
    assert contacts() == [], contacts()
    step("Halfop contacts only the IRC server of the user")

    # The same check fails when Halfop contacts somebody else, by name or by address.
    with SETTINGS.open("a") as settings:
        for host in FORBIDDEN:
            settings.write(f'\n[[network]]\nname = "{host}"\nhost = "{host}"\nnick = "ada"\n')
    window = Window()
    expected = [f"{FORBIDDEN[0]} tcp 6697", f"the name {FORBIDDEN[1]}"]
    wait(lambda: contacts() == expected, "the test does not see a forbidden contact")
    window.keys("ctrl+q")
    window.ended()
    step("the test sees a forbidden contact")


def test():
    step(f"the system is {run('sh', '-c', '. /etc/os-release; echo $PRETTY_NAME')}")
    wait(Path("/run/contacts").exists, "nobody notes the contacts")
    display = subprocess.Popen(["Xvfb", DISPLAY, "-screen", "0", "1300x900x24", "-noreset"], stderr=subprocess.DEVNULL)
    desktop = Desktop()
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
    window.picture("3-question")
    window.keys("Return")
    window.ended()
    assert unit("is-active") == "active"
    assert 'when-closed = "stay-connected"' in SETTINGS.read_text(), SETTINGS.read_text()
    step("the first closing asks, and Halfop stays connected")
    beth.say("are you still there, ada?")
    wait(lambda: "are you still there, ada?" in stored(), "a message is lost while the window is closed")
    step("the connection stays open while the window is closed")

    window = Window()
    window.picture("4-reopened")
    assert stored()[-3:] == ["does it work?", "yes, it does", "are you still there, ada?"], stored()
    step("the window opens again with all messages")
    window.keys("ctrl+f")
    window.type("still there")
    window.picture("5-found")
    window.keys("Escape")

    server.terminate()
    server.wait()
    window.picture("6-lost")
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
    window.picture("7-unread")
    left = unread()
    beth.say("one more")
    wait(lambda: unread() == left + 1, "a message counts as read before it is visible")
    window.keys("End")
    wait(lambda: unread() == 0, "the end of the chat does not count as read")
    step("only visible messages count as read")

    window.keys("ctrl+w")
    window.ended()
    test_window_crashes(beth, desktop)
    window = Window()

    memory = int(value("MemoryCurrent"))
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

    # The menu of the icon in the dock starts these.
    run("halfop", "--offline", env=os.environ | SCREEN)
    beth.wait(r"^:ada!\S+ QUIT")
    assert unit("is-active") == "active"
    window = Window()
    window.keys("F10", "o")
    beth.wait(r"^:ada!\S+ JOIN :?#fedora")
    step("all networks go offline and come back")

    window.keys("F10", "q")
    window.ended()
    beth.wait(r"^:ada!\S+ QUIT")
    wait(lambda: unit("is-active") == "inactive", "the background part does not end")
    assert "Restart" not in unit("status"), unit("status")
    step("Quit and Disconnect ends both parts")

    window = test_crashes(beth, desktop)
    SETTINGS.write_text(SETTINGS.read_text().replace("stay-connected", "quit"))
    # The background part looks at the file every two seconds.
    time.sleep(4)
    window.keys("ctrl+q")
    window.ended()
    beth.wait(r"^:ada!\S+ QUIT")
    wait(lambda: unit("is-active") == "inactive", "the background part does not end")
    step("with the other answer, a closed window ends both parts")

    journal = run("journalctl", "--user", "--unit", "halfop*", "--output", "cat")
    assert "localhost: online" in journal, journal
    for text in ("does it work?", "still there", "that was short"):
        assert text not in journal, "the journal has messages"
    step("the journal has the connections and no messages")

    test_licenses()
    test_contacts()
    server.terminate()
    keyring.terminate()
    display.terminate()


test()
