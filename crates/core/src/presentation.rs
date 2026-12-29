//! What the simulation says for a client to show: effects, sounds, audio
//! cues (FATE-157).
//!
//! Systems write these messages through [`Present`] or [`send`], and nothing
//! in the fixed step reads them. Inserting [`Headless`] before a scene is
//! built leaves them out altogether, which is what a server wants; the state
//! hash is the same either way.

use bevy_ecs::message::{Message, Messages};
use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;

use crate::{App, TickStart};

/// No client will read presentation messages: [`install`] does nothing.
/// Insert it before building the scene.
#[derive(Resource, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Headless;

/// Writes presentation messages, or drops them when there is no client.
#[derive(SystemParam)]
pub struct Present<'w, M: Message> {
    out: Option<ResMut<'w, Messages<M>>>,
}

impl<M: Message> Present<'_, M> {
    /// Sends `m` to the client, if there is one.
    pub fn write(&mut self, m: M) {
        if let Some(out) = &mut self.out {
            out.write(m);
        }
    }
}

/// Sends `m` to the client, if there is one, from an exclusive system.
pub fn send<M: Message>(world: &mut World, m: M) {
    if let Some(mut out) = world.get_resource_mut::<Messages<M>>() {
        out.write(m);
    }
}

/// Registers message `M` once, unless the app is [`Headless`]. With a client
/// that does not drain it, about `max_unread` messages are kept.
pub fn install<M: Message>(app: &mut App, max_unread: usize) {
    if app.world.contains_resource::<Headless>() || app.world.contains_resource::<Messages<M>>() {
        return;
    }
    app.world.init_resource::<Messages<M>>();
    let bound = move |mut m: ResMut<Messages<M>>| {
        if m.len() > max_unread {
            m.update();
        }
    };
    app.fixed.add_systems(bound.in_set(TickStart));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Message)]
    struct Ping;

    fn app(headless: bool) -> App {
        let mut app = App::new();
        if headless {
            app.world.insert_resource(Headless);
        }
        install::<Ping>(&mut app, 8);
        app.fixed
            .add_systems((|mut out: Present<Ping>| out.write(Ping)).in_set(crate::FixedUpdate));
        app.step_ticks(3);
        send(&mut app.world, Ping);
        app
    }

    #[test]
    fn a_client_gets_the_messages_and_a_headless_app_keeps_none() {
        let with = app(false);
        assert_eq!(with.world.resource::<Messages<Ping>>().len(), 4);
        assert!(!app(true).world.contains_resource::<Messages<Ping>>());
    }
}
