//! Keeps a conversation on its newest message, but lets go as soon as the reader scrolls up,
//! so they can read back while the reply is still being written.

use leptos::prelude::*;
use web_sys::Element;

/// How close to the end still counts as "reading the newest message", in pixels.
const NEAR: i32 = 48;

#[derive(Clone, Copy)]
pub struct Follow {
    on: StoredValue<bool>,
    top: StoredValue<i32>,
    /// The reader just reached for the list (wheel, scrollbar, touch): leave it alone until then,
    /// in clock milliseconds, so new text can't pull it back before their scroll has even begun.
    hold: StoredValue<f64>,
    /// Something arrived while the reader was looking further up.
    pub unseen: RwSignal<bool>,
}

impl Follow {
    pub fn new() -> Follow {
        Follow { on: StoredValue::new(true), top: StoredValue::new(0), hold: StoredValue::new(0.0), unseen: RwSignal::new(false) }
    }

    /// The list moved. Moving up is always the reader (Arcmin only ever scrolls down);
    /// coming back down to the end picks the newest message up again.
    pub fn scrolled(&self, list: &Element) {
        let top = list.scroll_top();
        let last = self.top.get_value();
        let gap = list.scroll_height() - top - list.client_height();
        let held = js_sys::Date::now() < self.hold.get_value();
        if !held && (gap <= 2 || (top > last && gap <= NEAR)) {
            self.on.set_value(true);
            self.seen();
        } else if top < last {
            self.on.set_value(false);
        }
        self.top.set_value(top);
    }

    /// The reader scrolled the wheel up, grabbed the scrollbar or touched the list.
    pub fn reached(&self) {
        self.on.set_value(false);
        self.hold.set_value(js_sys::Date::now() + 300.0);
    }

    /// Something new arrived: show it, unless the reader is looking further up.
    pub fn latest(&self, list: &Element) {
        // Look at where the list is right now first: the reader may have scrolled up a moment ago,
        // and the browser tells us about that a little late.
        self.scrolled(list);
        if self.on.get_value() {
            list.set_scroll_top(list.scroll_height());
        } else if !self.unseen.get_untracked() {
            self.unseen.set(true);
        }
    }

    /// Whether the reader is at the newest message (not looking back at older ones).
    pub fn following(&self) -> bool {
        self.on.get_value()
    }

    fn seen(&self) {
        if self.unseen.get_untracked() {
            self.unseen.set(false);
        }
    }

    /// The reader pressed "New message": go to the newest one and stay with it.
    pub fn jump(&self, list: &Element) {
        self.resume();
        list.set_scroll_top(list.scroll_height());
    }

    /// Go back to the newest message (the reader sent something, or opened another chat).
    pub fn resume(&self) {
        self.on.set_value(true);
        self.hold.set_value(0.0);
        self.seen();
    }

    /// The button that shows while there is something new below. It sits at the bottom edge of the list.
    pub fn button(self, list_ref: NodeRef<leptos::html::Div>) -> impl IntoView {
        view! {
            <Show when=move || self.unseen.get()>
                <button
                    class="new-message"
                    on:click=move |ev| {
                        ev.stop_propagation();
                        if let Some(list) = list_ref.get_untracked() {
                            self.jump(&list);
                        }
                    }
                >
                    "New message"
                    <span aria-hidden="true">" \u{2193}"</span>
                </button>
            </Show>
        }
    }
}
