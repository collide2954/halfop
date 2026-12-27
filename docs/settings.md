# The settings

`Ctrl+,` or "Settings" in the main menu opens the settings. A change counts at once. The search in the corner finds every setting, also those behind "Advanced".

## Messages

| Setting | Effect |
|---|---|
| Text size | The size of the messages and the field. The rest of the window follows the desktop |
| Monospace font | All letters have the same width, so code and tables keep their columns |
| Fewer nick colors | 12 colors that stay different for people who see red or green poorly, in place of 24 |
| Copy of several messages | A copy has the time, the nick and the text, or only a part of them |
| Emoji for typed signs | A sign such as `:)` appears as a picture |

## Notifications

A notification can leave out the text of the message, and it can have a sound.

A message with one of your **keywords** counts as a mention. It has a number in the list and sends a notification.

- A keyword is a whole word. "art" finds "The ART of it" and does not find "start".
- A keyword counts everywhere, in one network or in one channel.
- With "Regular expression", `bug [0-9]+` finds "bug 7" and "Bug 2391".

## Privacy

Others see you as away while the screen is locked, and while nobody uses the computer. They read "Away", or the text in "Message while I am away". When you come back, you are no longer away. `/away` and a reason marks you as away by hand. This stays until you type `/back`, whatever the screen does.

Halfop does not tell others that you are typing until you allow it. "Message when I leave a network" is the text that others see when you disconnect. It is empty at first.

"History" shows the space that the messages need, and [exports or deletes](history.md) them.

"Delete All Data" deletes the messages, networks, settings, drafts and passwords of Halfop from this computer, after you type a word. Then Halfop closes. If a password stays because the keyring does not open, Halfop tells you. Your own files in its folders stay.

## Networks

A click on a network opens its settings. Below the networks, you decide what happens when the window closes, and whether Halfop starts when you log in.

On a metered connection, such as the hotspot of a phone, Halfop stays connected, because chat needs little data. It asks before it loads the channel list of a network. "Disconnect" leaves all networks instead, until the computer has another connection or you connect a network yourself. The desktop knows which connections are metered, and its network settings can change that.

## Settings of one chat

"Chat Settings…" in the menu of a chat opens what this chat does otherwise than the others. "Default" follows the general setting, also when you change it later. A channel can notify you of each message, and then counts all of them. With a screen reader, Halfop says the mentions in the open channel and all messages of an open private chat. You can change that for each chat, too. The last two rows [export and delete](history.md) its messages.

## Shortcuts

A click on a shortcut asks for its new keys. `Backspace` leaves the action without keys, and the arrow beside a changed shortcut brings the usual keys back. If another action has the keys already, Halfop names it and takes them from there after you confirm.

A shortcut needs `Ctrl`, `Alt` or `Super`, or is a function key. Some keys always do the same, such as `Ctrl+C`, `Ctrl+V` and `Alt+1` to `Alt+9`. `Ctrl+?` shows all keys.

`Ctrl++` and `Ctrl+-` change the size of the messages, and `Ctrl+0` resets it. The rest of the window follows the text size of the desktop.

## The settings file

All settings are in `~/.config/halfop/settings.toml`. You can change them there while Halfop runs. It keeps your comments, and tells you the line of a mistake. Passwords are not in this file, because the keyring of the desktop has them. An empty text takes a shortcut away.

```toml
[messages]
monospace = true
copy = "nick-and-text"

[notifications]
sound = true

[[notifications.keywords]]
text = "silverblue"

[[notifications.keywords]]
text = "bug [0-9]+"
is-pattern = true
network = "Libera.Chat"
channel = "#fedora"

[privacy]
away-when-locked = false
quit-text = "Bye"

[connections]
start-at-login = false

[shortcuts]
search = "Ctrl+J"
mark-all-as-read = ""

[[chat]]
network = "Libera.Chat"
name = "#rust"
monospace = true
notify-always = true
```
