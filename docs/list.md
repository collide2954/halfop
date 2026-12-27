# The list of chats

The sidebar shows your networks with their channels and private chats. The order is yours, and nothing moves by itself. A new chat goes to the end of its network.

## Signs

- A **bold** name has new messages.
- A number counts the messages for you: mentions in a channel, and every message in a private chat.
- A gray name with a crossed bell is a muted chat.
- A pencil marks a chat with a text that you have not sent.

## Change the order

Drag a chat to its new place. A line shows where it lands. With the keyboard, `Alt+Shift+Up` and `Alt+Shift+Down` move the open chat.

## Change the width

Drag the edge between the list and the chat, or press `Alt+Shift+Left` and `Alt+Shift+Right`. A double click on the edge gives the list its first width again.

## Pin a chat

"Pin to Top" in the menu of a chat puts it above all networks. The name of its network stands beside it. `Alt+1` to `Alt+9` open the first nine pinned chats. You can also drag a chat between other pinned ones.

The menu opens with a right click, with a long press, or with the menu key. The open chat has the same menu in the header.

## Mute a chat

"Mute" makes a chat quiet for an hour, for a day, or until you change it.

| Chat | New message | Mention of you |
|---|---|---|
| Muted channel | No sign | Number and notification |
| Muted channel with "Mute Mentions Too" | No sign | No sign |
| Muted private chat | No sign | No sign |

## Detach a channel

"Detach" hides a channel that you want to stay in but rarely read. Halfop remains in the channel and stores its messages. When someone mentions you there, the channel returns to its old place and notifies you. It then stays in the list until you detach it again.

Each network has a row such as "4 detached" that shows its hidden channels. `Ctrl+K` finds them too. A pinned channel must lose its pin before you can detach it.

## Mark everything as read

"Mark All as Read" in the menu of a network counts all its chats as read. `Shift+Escape` does this for all networks. The button "Undo" is there for ten seconds.

## Return to a channel

A channel stays in the list when someone removes you from it, or when it does not let you in. A line above the messages then says why, and its button tries again.

## Join several channels at once

Paste a list such as `#gtk #rust, #python` into the field that `Ctrl+K` opens. Each name needs its sign, and spaces, commas or lines can separate them. Halfop joins the channels as fast as the network allows and shows at the end which of them refused you, each with its reason. The command `/join #gtk,#rust` does the same.

## Join a channel with a password

Halfop asks for the password when a channel wants one, and keeps it in your keyring once the channel has taken it. The next time, it joins without a question. The command `/join #channel password` does the same. The settings file never contains the password.

## Copy the address of a channel

"Copy Address" in the menu of a channel copies a link such as `ircs://irc.libera.chat/#gtk`. Other people can open it with their own chat program.

## Open a link to a channel

A click on a link such as `ircs://irc.libera.chat/#gtk` in your browser opens Halfop. If you are in the channel, it opens at once. Otherwise Halfop shows the network and the channel, and joins only after you confirm, because any website can contain such a link. If you do not have the network yet, the form for a new one opens with the address from the link.

## Find a channel

"Browse Channels…" in the menu of a network shows all public channels of that network. The command `/list` does the same.

- The channels with the most members come first.
- The search looks at names and topics. Each word that you type must fit.
- `>100` in the search shows only channels with more than 100 members.
- Enter joins the first channel, and a click joins any other. A channel that you are in already only opens.

The list of a large network has thousands of channels, so Halfop asks for it once and stores it. The line below the title says how old it is. The button beside the search gets a new list, and the first look after a day does this by itself. Servers do not send channels with one or two members if they can leave them out.

When you add your first network without a channel, this list opens after the connection.
