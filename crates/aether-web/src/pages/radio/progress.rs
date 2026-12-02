//! Page-scoped progress invalidation. The stream carries hints, not counts.
use crate::api::{
    client::ApiClient,
    radio::{SoundRebuild, enrichment_progress, sound_rebuild},
};
use std::{cell::Cell, rc::Rc};
use vertigo::{DomElement, DomNode, DropResource, Value, bind, get_driver};

#[derive(serde::Deserialize)]
struct Ticket {
    ticket: String,
}

struct Watch {
    client: ApiClient,
    note: Value<Option<SoundRebuild>>,
    alive: Cell<bool>,
    busy: Cell<bool>,
    pending: Cell<bool>,
    complete: Cell<bool>,
    connected: Cell<bool>,
    id: String,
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
    fn connect(self: &Rc<Self>) {
        if self.connected.replace(true) {
            return;
        }
        let me = self.clone();
        get_driver().spawn(async move {
            let answer = me.client.post_empty::<Ticket>("/api/events/ticket").await;
            if !me.alive.get() {
                return;
            }
            let ok = answer.is_ok_and(|t| {
                matches!(
                    get_driver()
                        .dom_access()
                        .root("window")
                        .call(
                            "aetherOpenProgress",
                            vec![me.id.clone().into(), t.ticket.into()]
                        )
                        .fetch(),
                    vertigo::JsJson::True
                )
            });
            if !ok {
                me.connected.set(false);
            }
        });
    }
}
thread_local! { static SEQ: Cell<u64> = const { Cell::new(0) }; }
pub(super) fn bridge(client: &ApiClient, note: Value<Option<SoundRebuild>>) -> DomNode {
    let id = SEQ.with(|s| {
        s.set(s.get() + 1);
        format!("radio-progress-{}", s.get())
    });
    let me = Rc::new(Watch {
        client: client.clone(),
        note,
        alive: Cell::new(true),
        busy: Cell::new(false),
        pending: Cell::new(false),
        complete: Cell::new(false),
        connected: Cell::new(false),
        id: id.clone(),
    });
    let input = DomElement::new("input")
        .attr_static("type", "hidden")
        .attr("id", id)
        .on_input(bind!(me, |cmd: String| {
            match cmd.as_str() {
                "refresh" => me.refresh(),
                "closed" => {
                    me.connected.set(false);
                }
                _ => {}
            }
        }));
    if get_driver().is_browser() {
        let script = include_str!("progress.js");
        vertigo::js! {window.eval(script)};
        let init = me.clone();
        get_driver().spawn(async move {
            if init.alive.get() {
                init.refresh();
                init.connect();
            }
        });
        input.append_drop_resource(get_driver().set_interval(
            super::REBUILD_POLL_MS,
            bind!(me, || {
                if !me.complete.get() {
                    me.refresh();
                }
                me.connect();
            }),
        ));
        input.append_drop_resource(DropResource::new(move || {
            me.alive.set(false);
            get_driver()
                .dom_access()
                .root("window")
                .call("aetherCloseProgress", vec![me.id.clone().into()])
                .exec();
        }));
    }
    input.into()
}
