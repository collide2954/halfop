# The history

Halfop keeps every message on your computer until you delete it, in `~/.local/share/halfop/history.db`. Only your user can read the file. It is not encrypted, so a backup of your home folder has the messages, too.

"History" on the page Privacy of the settings shows the space on the disk, and has the two forms below. "Chat Settings…" in the menu of a chat opens the same forms for this chat.

## Exporting messages

The form asks for the network, the chat and the time. Its button counts the messages. You can select chats that you closed, and networks that you removed without their history.

| Format | Content |
|---|---|
| Text to Read | What people wrote, each message with its time in your time zone. Topics and removed people are there, and people who joined or left are not |
| JSON for Programs | A list with every detail of each line |

The file goes to your folder for downloads, and only your user can read it. A second file with the same name gets a number. The messages of people you ignore are in it too, and the number of messages counts them.

An entry of the JSON list looks like this:

```json
{
  "network": "Libera.Chat",
  "chat": "#rust",
  "time": "2026-12-27T19:14:05.123Z",
  "kind": "message",
  "nick": "adam",
  "account": "adam",
  "who": null,
  "text": "\u0002new\u0002 release",
  "own": false,
  "mention": false,
  "id": "abc123",
  "note": null
}
```

- `kind` is `message`, `action`, `notice`, `service`, `join`, `leave`, `quit`, `nick`, `kick`, `mode`, `topic`, `server`, `file`, `deleted` or `absence`.
- `who` is the person whom `nick` removed, or the one who deleted the message.
- `text` has the signs for bold letters and colors, as the sender wrote them. After a change of a nick, it is the new nick.
- `account` and `id` are there if the server sent them.
- `note` is the note of a saved message, and an empty text for a saved message without one.
- The chat with an empty name is the page of the network, with the messages of the server.

## Deleting messages

The form asks the same, and Halfop then asks once more, because nobody can bring the messages back.

- [Saved messages](messages.md#saved-messages) stay with their notes, and so does a message that waits for the connection.
- What you wrote to others stays with them.
- A server or a bouncer that sends old messages again does not bring deleted ones back. This does not hold for a deletion that starts at a chosen day.
- Halfop overwrites the texts in its file, and removes the search index and its own backups along with them. A copy of the disk or a backup of another program can still have them.

"Delete All Data" on the same page also takes the settings, networks and passwords. The menu of a message deletes only this message.
