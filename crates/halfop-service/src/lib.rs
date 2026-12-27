//! The background part of Halfop. It keeps the connections open and the history on the disk, and any
//! number of windows can show them.

pub mod channel_lists;
pub mod command;
pub mod connection;
pub mod crash;
mod data;
pub mod desktop;
pub mod hub;
pub mod mention;
pub mod notification_server;
pub mod notifications;
pub mod program;
pub mod run;
pub mod secrets;
pub mod settings;
pub mod store;
pub mod window_process;
