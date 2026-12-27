//! An IRC client without input or output.
//!
//! [`Client`] receives the bytes of a connection and the current time. It returns the bytes to send and
//! the events that a program shows or stores. The caller opens the connection and keeps the clock, so a
//! test controls both.

mod channel;
mod client;
mod command;
mod delivery;
mod event;
mod line;
mod list;
mod message;
mod nickserv;
mod outbox;
mod person;
mod presence;
mod receive;
mod registration;
mod service;
mod settings;
mod support;
mod typing;

pub use channel::{Channel, Member};
pub use client::{Client, Moment, Output};
pub use delivery::Form;
pub use event::{Event, Failure, Kind, Line};
pub use line::Lines;
pub use list::{ListEnd, Listed};
pub use message::{Message, ParseError, Source, Tag};
pub use person::Person;
pub use receive::refuses_join;
pub use service::is_service;
pub use settings::{Key, Login, Settings};
pub use support::{CaseMapping, Support};
pub use typing::Typing;
