//! Page-scoped progress invalidation. The stream carries hints, not counts.
use crate::api::{
    client::ApiClient,
    radio::{SoundRebuild, enrichment_progress, sound_rebuild},
};
use std::{cell::Cell, rc::Rc};
use vertigo::{DomNode, DropResource, Value, bind, get_driver};

struct Watch {
    client: ApiClient,
    note: Value<Option<SoundRebuild>>,
    alive: Cell<bool>,
    busy: Cell<bool>,
    pending: Cell<bool>,
    complete: Cell<bool>,
}
impl Watch {
    fn refresh(self: &Rc<Self>) {
        if !self.alive.get() {
            return;
        }
        if self.busy.replace(true) {
            self.pending.set(true);
            return;
        }
        let me = self.clone();
        get_driver().spawn(async move {
            loop {
                let response = enrichment_progress(&me.client).await;
                if !me.alive.get() {
                    return;
                }
                if let Ok(p) = response {
                    me.complete.set(p.is_fully_complete);
                    me.note.set(sound_rebuild(&p));
                }
                if !me.pending.replace(false) {
                    break;
                }
            }
            me.busy.set(false);
        });
    }
}
pub(super) fn bridge(client: &ApiClient, note: Value<Option<SoundRebuild>>) -> DomNode {
    let me = Rc::new(Watch {
        client: client.clone(),
        note,
        alive: Cell::new(true),
        busy: Cell::new(false),
        pending: Cell::new(false),
        complete: Cell::new(false),
    });
    let input = super::super::enrichment_events::subscribe(client, bind!(me, || me.refresh()));
    if get_driver().is_browser() {
        let init = me.clone();
        get_driver().spawn(async move {
            init.refresh();
        });
        input.append_drop_resource(get_driver().set_interval(
            super::REBUILD_POLL_MS,
            bind!(me, || {
                if !me.complete.get() {
                    me.refresh();
                }
            }),
        ));
        input.append_drop_resource(DropResource::new(move || me.alive.set(false)));
    }
    input.into()
}
