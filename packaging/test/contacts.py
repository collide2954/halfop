"""Record whom the programs of a user contact. This runs as root in the container of the test.

The container has no network. This adds one that leads nowhere, so that each attempt gets as far as the firewall, and a
name server that knows no name. Whoever connects to the socket gets all contacts so far, except those with the IRC
server of the test.
"""

import json
import os
import re
import socket
import struct
import subprocess
import threading
from pathlib import Path

USER = 1000
SOCKET = Path("/run/contacts")
# These addresses are reserved for documentation.
NAME_SERVER = "192.0.2.53"
NETWORK = """
link add outside type veth peer name nowhere
link set nowhere up
address add 192.0.2.2/24 dev outside
address add 192.0.2.53/32 dev outside
address add 2001:db8::2/64 dev outside nodad
link set outside up
route add default via 192.0.2.1 dev outside
route add default via 2001:db8::1 dev outside
"""
FIREWALL = f"""
table inet contacts {{
    set v4 {{ typeof ip daddr . meta l4proto . th dport; flags dynamic; size 65535; }}
    set v6 {{ typeof ip6 daddr . meta l4proto . th dport; flags dynamic; size 65535; }}
    set other {{ typeof meta l4proto; flags dynamic; size 256; }}
    chain output {{
        type filter hook output priority filter;
        meta skuid {USER} jump person
    }}
    chain person {{
        oifname "lo" tcp dport {{ 6667, 6697 }} accept comment "the IRC server of the test"
        tcp flags & (syn | ack) != syn accept comment "not a new connection"
        ip daddr {NAME_SERVER} udp dport 53 accept comment "the name server notes the names"
        ip version 4 meta l4proto {{ tcp, udp }} add @v4 {{ ip daddr . meta l4proto . th dport }}
        ip6 version 6 meta l4proto {{ tcp, udp }} add @v6 {{ ip6 daddr . meta l4proto . th dport }}
        meta l4proto != {{ tcp, udp }} add @other {{ meta l4proto }}
    }}
}}
"""

names = set()


def user_of(port):
    """The owner of a UDP socket, which stays open while it waits for the answer."""
    for line in Path("/proc/net/udp").read_text().splitlines()[1:]:
        fields = line.split()
        if int(fields[1].split(":")[1], 16) == port:
            return int(fields[7])
    return None


def serve_names(server):
    """Notes each name, and answers that it does not exist."""
    while True:
        query, sender = server.recvfrom(4096)
        labels, place = [], 12
        while query[place]:
            labels.append(query[place + 1 : place + 1 + query[place]].decode(errors="replace"))
            place += 1 + query[place]
        if user_of(sender[1]) == USER:
            names.add(".".join(labels))
        question = query[12 : place + 5]
        server.sendto(query[:2] + struct.pack(">HHHHH", 0x8183, 1, 0, 0, 0) + question, sender)


def contacts():
    found = {f"the name {name}" for name in names}
    result = subprocess.run(["nft", "--json", "list", "table", "inet", "contacts"], capture_output=True, check=True)
    for entry in json.loads(result.stdout)["nftables"]:
        for element in entry.get("set", {}).get("elem", []):
            element = element.get("elem", element) if isinstance(element, dict) else element
            element = element.get("val", element) if isinstance(element, dict) else element
            found.add(" ".join(map(str, element["concat"])) if isinstance(element, dict) else str(element))
    return sorted(found)


def main():
    subprocess.run(["ip", "-batch", "-"], input=NETWORK, text=True, check=True)
    subprocess.run(["nft", "--file", "-"], input=FIREWALL, text=True, check=True)
    server = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    server.bind((NAME_SERVER, 53))
    threading.Thread(target=serve_names, args=[server], daemon=True).start()
    # Each program asks the name server itself, and no service of the system does it for all.
    services = Path("/etc/nsswitch.conf").resolve()
    services.write_text(re.sub(r"(?m)^hosts:.*", "hosts: files dns", services.read_text()))
    resolver = Path("/etc/resolv.conf")
    if resolver.is_symlink():
        resolver.unlink()
    resolver.write_text(f"nameserver {NAME_SERVER}\n")
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(str(SOCKET))
        os.chmod(SOCKET, 0o666)
        listener.listen()
        while True:
            visitor, _ = listener.accept()
            with visitor:
                visitor.sendall(json.dumps(contacts()).encode())


main()
