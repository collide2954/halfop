//! What the user does on a network besides writing messages.

use crate::client::{Client, Moment};
use crate::message::Message;

impl Client {
    pub fn invite(&mut self, nick: &str, channel: &str, now: Moment) {
        self.send(&Message::new("INVITE", [nick, channel]), now);
    }

    /// Removes a person from a channel.
    pub fn kick(&mut self, channel: &str, nick: &str, reason: Option<&str>, now: Moment) {
        let params = [Some(channel), Some(nick), reason];
        self.send(&Message::new("KICK", params.into_iter().flatten()), now);
    }

    /// Asks who a person is. The answer comes in more than one [`Event::Answer`](crate::Event::Answer).
    pub fn who_is(&mut self, nick: &str, now: Moment) {
        self.send(&Message::new("WHOIS", [nick]), now);
    }

    /// Says to others that the user is not there, also after the next connection. Without a text, the user is back.
    ///
    /// The server confirms it with a text, which only matters after a command of the user.
    pub fn set_away(&mut self, text: Option<&str>, wants_answer: bool, now: Moment) {
        self.away = text.map(str::to_owned);
        self.wants_away_answer = wants_answer;
        if self.is_online() {
            self.send(&Message::new("AWAY", text), now);
        }
    }

    /// Gives a role to a person, such as `o`, or takes it away.
    pub fn set_role(&mut self, channel: &str, nick: &str, role: char, is_set: bool, now: Moment) {
        let sign = if is_set { '+' } else { '-' };
        self.send(&Message::new("MODE", [channel, &format!("{sign}{role}"), nick]), now);
    }

    /// Bans a person or a mask such as `*!*@example.org` from a channel, or ends the ban.
    pub fn set_ban(&mut self, channel: &str, who: &str, is_set: bool, now: Moment) {
        let mask = self.ban_mask(channel, who);
        self.send(&Message::new("MODE", [channel, if is_set { "+b" } else { "-b" }, &mask]), now);
    }

    /// The mask that fits a person for the longest time: the account, else the address, else the nick.
    fn ban_mask(&self, channel: &str, who: &str) -> String {
        if who.contains(['!', '@', '*', ':', '$', '~']) {
            return who.to_owned();
        }
        let member =
            self.channel(channel).and_then(|channel| channel.members.get(&self.support.fold(who)));
        let account = member.and_then(|member| member.account.as_ref());
        if let Some(mask) = account.and_then(|account| self.support.account_mask(account)) {
            return mask;
        }
        match member.and_then(|member| member.host.as_ref()) {
            Some(host) => format!("*!*@{host}"),
            None => format!("{who}!*@*"),
        }
    }

    /// Sends a line as the user wrote it.
    pub fn send_raw(&mut self, line: &str, now: Moment) {
        let line = line.replace(['\r', '\n', '\0'], " ");
        self.push_line(line);
        self.flush(now.at);
    }
}

/// The text of a numeric that describes a person, or nothing if it says nothing.
pub fn describe(number: u16, params: &[String]) -> Option<String> {
    let param = |index: usize| params.get(index).map_or("", String::as_str);
    let (nick, last) = (param(0), params.last().map_or("", String::as_str));
    match number {
        301 => Some(format!("{nick} is away: {last}")),
        311 => Some(format!("{nick} is {}@{}, with the name {last}", param(1), param(2))),
        312 => Some(format!("{nick} uses the server {} ({last})", param(1))),
        317 => {
            param(1).parse().ok().map(|seconds| format!("{nick} was quiet for {}", time(seconds)))
        }
        318 => None,
        319 => Some(format!("{nick} is in {}", last.trim())),
        330 => Some(format!("{nick} is logged in as {}", param(1))),
        341 => Some(format!("You invited {nick} to {}", param(1))),
        _ => Some(params.join(" ")),
    }
}

/// A time in its largest unit, such as "2 hours".
fn time(seconds: u64) -> String {
    let units = [(24 * 60 * 60, "day"), (60 * 60, "hour"), (60, "minute")];
    let unit = units.into_iter().find(|(length, _)| seconds >= *length);
    let Some((length, unit)) = unit else { return "less than a minute".to_owned() };
    let count = seconds / length;
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_has_one_unit() {
        for (seconds, text) in [
            (59, "less than a minute"),
            (60, "1 minute"),
            (7199, "1 hour"),
            (7200, "2 hours"),
            (200_000, "2 days"),
        ] {
            assert_eq!(time(seconds), text);
        }
    }
}
