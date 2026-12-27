//! Plays systemd on a bus of its own. Its only unit is the background part, which can stay off after several crashes.

use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use gtk::prelude::*;
use gtk::{gio, glib};

const NAME: &str = "org.freedesktop.systemd1";
const UNIT_PATH: &str = "/org/freedesktop/systemd1/unit/halfop_2eservice";
const INTERFACES: &str = "<node>
    <interface name='org.freedesktop.systemd1.Manager'>
        <method name='LoadUnit'><arg type='s' direction='in'/><arg type='o' direction='out'/></method>
        <method name='ResetFailedUnit'><arg type='s' direction='in'/></method>
        <method name='StartUnit'>
            <arg type='s' direction='in'/><arg type='s' direction='in'/><arg type='o' direction='out'/>
        </method>
        <method name='RestartUnit'>
            <arg type='s' direction='in'/><arg type='s' direction='in'/><arg type='o' direction='out'/>
        </method>
    </interface>
    <interface name='org.freedesktop.systemd1.Unit'>
        <property name='ActiveState' type='s' access='read'/>
    </interface>
</node>";

#[derive(Debug, Default)]
struct State {
    /// The bus knows the name.
    is_ready: bool,
    has_failed: bool,
    /// How often the window asked for the state since then.
    questions: u32,
    is_forgotten: bool,
    starts: u32,
}

#[derive(Debug, Default)]
pub struct Systemd {
    state: Mutex<State>,
    changed: Condvar,
}

impl Systemd {
    pub fn start(address: &str) -> Arc<Self> {
        let systemd = Arc::<Self>::default();
        let (own, address) = (Arc::clone(&systemd), address.to_owned());
        thread::spawn(move || {
            let context = glib::MainContext::new();
            context.with_thread_default(|| own.serve(&address, &context)).unwrap();
        });
        // The window can ask for the unit from its first moment.
        systemd.wait_until(|state| state.is_ready);
        systemd
    }

    /// The background part crashes, and systemd does not start it again.
    pub fn fail(&self) {
        *self.state.lock().unwrap() =
            State { is_ready: true, has_failed: true, ..State::default() };
    }

    /// Waits until the window has seen that. It asks only once before it tells the user.
    pub fn wait_for_question(&self) {
        self.wait_until(|state| state.questions > 0);
    }

    pub fn wait_for_start(&self) {
        self.wait_until(|state| state.starts > 0);
    }

    fn wait_until(&self, is_done: impl Fn(&State) -> bool) {
        let state = self.state.lock().unwrap();
        drop(self.changed.wait_while(state, |state| !is_done(state)).unwrap());
    }

    fn serve(self: &Arc<Self>, address: &str, context: &glib::MainContext) {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let bus =
            gio::DBusConnection::for_address_sync(address, flags, None, gio::Cancellable::NONE)
                .unwrap();
        let interfaces = gio::DBusNodeInfo::for_xml(INTERFACES).unwrap();
        let interface = |name: &str| interfaces.lookup_interface(name).unwrap();
        let own = Arc::clone(self);
        bus.register_object(
            "/org/freedesktop/systemd1",
            &interface("org.freedesktop.systemd1.Manager"),
        )
        .method_call(move |_, _, _, _, method, _, call| call.return_result(Ok(own.answer(method))))
        .build()
        .unwrap();
        let own = Arc::clone(self);
        bus.register_object(UNIT_PATH, &interface("org.freedesktop.systemd1.Unit"))
            .property(move |_, _, _, _, _| own.active_state().to_variant())
            .build()
            .unwrap();
        bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            Some(&(NAME, 0_u32).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            -1,
            gio::Cancellable::NONE,
        )
        .unwrap();
        self.state.lock().unwrap().is_ready = true;
        self.changed.notify_all();
        loop {
            context.iteration(true);
        }
    }

    fn answer(&self, method: &str) -> Option<glib::Variant> {
        let path = |path: &str| glib::variant::ObjectPath::try_from(path.to_owned()).unwrap();
        let mut state = self.state.lock().unwrap();
        match method {
            "LoadUnit" => return Some((path(UNIT_PATH),).to_variant()),
            "ResetFailedUnit" => {
                state.is_forgotten = true;
                return None;
            }
            // systemd answers at once, and refuses the start afterwards.
            _ if state.has_failed && !state.is_forgotten => {}
            _ => {
                state.has_failed = false;
                state.starts += 1;
                self.changed.notify_all();
            }
        }
        drop(state);
        Some((path("/org/freedesktop/systemd1/job/1"),).to_variant())
    }

    fn active_state(&self) -> &'static str {
        let mut state = self.state.lock().unwrap();
        state.questions += 1;
        self.changed.notify_all();
        if state.has_failed { "failed" } else { "active" }
    }
}
