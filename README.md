# Halfop

An IRC app for GNOME. A part without a window keeps your connections open from login to logout, so you miss nothing while
the window is closed.

![A channel in Halfop](crates/halfop-window/tests/look/chat-light.png)

Halfop is at an early stage and has no release yet. This works today:

- One or more networks, always over TLS unless you turn it off for a network
- Login with a password, which stays in the keyring of GNOME
- Channels and private messages, with the members, their roles and the topic
- Notifications for mentions and private messages, with a button that mutes a chat for an hour
- A local [history](docs/history.md) of every message, with a [search](docs/search.md) and an export
- A [list of chats](docs/list.md) in your own order, with pinned, muted and detached ones
- A [peek](docs/peek.md) at a chat, which stays unread
- [Settings](docs/settings.md) for keywords, colors, shortcuts and the size of the text
- A menu for each [message](docs/messages.md), and a copy of several messages with their times and nicks
- A [list of all public channels](docs/list.md) of a network, and links to channels in a browser
- Channels with a password, and several channels at once from a pasted list
- Pages with all [mentions](docs/messages.md#mentions) and all [saved messages](docs/messages.md#saved-messages), which
  can have a note
- A new connection after sleep or a lost network
- Away for others while the screen is locked

Spell check and image previews come next. Later versions get columns with several chats, proxies, bots and tools for
operators.

## Build

`packaging` has the recipe for an RPM package for Fedora 45, regular or Silverblue. Podman builds it in a container:

```sh
podman build --tag halfop-build --file packaging/Containerfile packaging
mkdir packages
podman run --rm --init --cap-add SYS_ADMIN --security-opt label=disable \
    --volume "$PWD:/source:ro" --volume "$PWD/packages:/out" halfop-build /source/packaging/build.sh /out
```

Regular Fedora installs it with `dnf`, and Silverblue with `rpm-ostree` and a restart:

```sh
sudo dnf install ./packages/halfop-*.x86_64.rpm
```

```sh
rpm-ostree install ./packages/halfop-*.x86_64.rpm
```

### Without a package

The window starts the other program from its own folder, so build both before you run it:

```sh
cargo build && cargo run --bin halfop
```

## Settings

"Settings" in the main menu has the settings that people change most, and its search finds the others. The window writes
`~/.config/halfop/settings.toml`. You can also edit that file, and Halfop reads each change while its window is open.
[The settings](docs/settings.md) explains both.

## Crashes

A crash leaves a short report without messages, nicks, channels and host names in `~/.local/state/halfop/crashes`. "About
Halfop" in the main menu shows the last five below "Troubleshooting", and copies them.

## Tests

Each push builds the package, installs it in a container of both systems, and uses it there with a real IRC server. The
test types into the window, closes it, takes the server away, crashes both parts, logs out and logs in again.
It fails if Halfop contacts anything except that server.

A container cannot test a real login screen, a computer that goes to sleep, or a real graphics card.

| Crate | Contents |
|:--|:--|
| `halfop-irc` | The protocol, without a network or a clock of its own |
| `halfop-crash` | The report after a crash, without private data |
| `halfop-link` | The messages between the two programs |
| `halfop-service` | The part without a window, with the connections and the history |
| `halfop-window` | The window |

`docs/design.md` has the rules for the look of the window, and tests enforce them.

## License

Halfop is free software under the GNU General Public License, version 3 or later.
