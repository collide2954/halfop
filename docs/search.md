# Search

`Ctrl+F` opens the search in the current chat. The switch beside the field changes it to all chats, and `Escape` goes back
to the chat.

A search finds a text in any part of a word, and it treats small and capital letters the same. It needs at least three
letters or a filter. Several words can stand anywhere in a message. Quotation marks keep them together:
`"broken shadows"`.

| Filter | What it finds |
|:--|:--|
| `from:adam` | Messages of a person |
| `in:#fedora` | Messages in a chat |
| `on:Libera.Chat` | Messages on a network |
| `after:2026-12-24` | From this day on |
| `before:2026-12` | Before this month |
| `has:link` | Messages with a link |
| `is:mention` | Messages that mention you |
| `is:private` | Messages in private chats |
| `is:saved` | Messages that you [saved](messages.md#saved-messages) |

- A minus sign turns a filter or a word around: `-from:adam` leaves out the messages of this person.
- The same filter twice finds both: `from:adam from:beth`.
- A date is a day, a month or a year, such as `2026-12-24`, `2026-12` or `2026`.
- After `from:` and `in:`, `Tab` completes the first name below the field.

A search also finds the notes of saved messages.

A click on a message opens its chat at this place, and marks the message for two seconds. The keyboard does the same
with `Down` and `Enter`. A chat that you have closed opens again. The button "Newest" goes back to the end of the chat.

The search runs on your computer and reads only the history that Halfop stored there.
