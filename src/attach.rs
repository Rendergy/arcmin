//! Pictures in a chat box: paste them, drop them on the box, or pick them with the + button. They
//! wait as thumbnails above the box and go with the next message.

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

/// Most pictures in one message (Arcmin's backend checks this too).
const MOST: usize = 10;

#[derive(Clone)]
pub struct Waiting {
    id: usize,
    /// A data URL: shown as is, and sent to Arcmin as is.
    url: String,
}

/// The pictures waiting in one chat box.
#[derive(Clone, Copy)]
pub struct Tray {
    list: RwSignal<Vec<Waiting>>,
    next: StoredValue<usize>,
    /// A picture is being dragged over the box.
    pub dropping: RwSignal<bool>,
}

impl Tray {
    pub fn new() -> Self {
        Tray { list: RwSignal::new(Vec::new()), next: StoredValue::new(0), dropping: RwSignal::new(false) }
    }

    pub fn is_empty(&self) -> bool {
        self.list.with(|l| l.is_empty())
    }

    /// Take the waiting pictures to send them (the tray empties).
    pub fn take(&self) -> Vec<String> {
        let list = self.list.get_untracked();
        self.list.set(Vec::new());
        list.into_iter().map(|w| w.url).collect()
    }

    fn add_file(&self, file: web_sys::File) {
        if !file.type_().starts_with("image/") {
            return;
        }
        let Ok(reader) = web_sys::FileReader::new() else { return };
        let (list, next, done) = (self.list, self.next, reader.clone());
        let onload = Closure::once(move || {
            let Some(url) = done.result().ok().and_then(|v| v.as_string()) else { return };
            let id = next.get_value();
            next.set_value(id + 1);
            list.update(|l| {
                if l.len() < MOST {
                    l.push(Waiting { id, url });
                }
            });
        });
        reader.set_onload(Some(onload.as_ref().unchecked_ref()));
        onload.forget();
        let _ = reader.read_as_data_url(&file);
    }

    fn add_files(&self, files: Option<web_sys::FileList>) {
        let Some(files) = files else { return };
        for i in 0..files.length() {
            if let Some(file) = files.get(i) {
                self.add_file(file);
            }
        }
    }

    /// Pasting: pictures on the clipboard join the tray; words paste into the box as usual.
    pub fn paste(&self, ev: web_sys::ClipboardEvent) {
        let Some(data) = ev.clipboard_data() else { return };
        let items = data.items();
        for i in 0..items.length() {
            let Some(item) = items.get(i) else { continue };
            if item.kind() == "file" && item.type_().starts_with("image/") {
                if let Ok(Some(file)) = item.get_as_file() {
                    self.add_file(file);
                }
            }
        }
    }

    pub fn drag_over(&self, ev: web_sys::DragEvent) {
        let has_files = ev.data_transfer().is_some_and(|d| d.types().iter().any(|t| t.as_string().as_deref() == Some("Files")));
        if has_files {
            ev.prevent_default();
            self.dropping.set(true);
        }
    }

    pub fn drop(&self, ev: web_sys::DragEvent) {
        self.dropping.set(false);
        if let Some(data) = ev.data_transfer() {
            ev.prevent_default();
            self.add_files(data.files());
        }
    }
}

/// The waiting pictures, each with a button to take it out.
#[component]
pub fn TrayView(tray: Tray) -> impl IntoView {
    view! {
        <Show when=move || !tray.is_empty()>
            <div class="picture-tray">
                <For each=move || tray.list.get() key=|w| w.id let:w>
                    <div class="tray-picture">
                        <img src=w.url.clone() alt="Picture to send" />
                        <button
                            class="tray-remove"
                            aria-label="Take this picture out"
                            title="Take out"
                            on:click=move |_| tray.list.update(|l| l.retain(|x| x.id != w.id))
                        >
                            <svg viewBox="0 0 24 24" width="12" height="12" aria-hidden="true">
                                <path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" />
                            </svg>
                        </button>
                    </div>
                </For>
            </div>
        </Show>
    }
}

/// The + button that picks pictures from the computer.
#[component]
pub fn AttachButton(tray: Tray) -> impl IntoView {
    let input = NodeRef::<html::Input>::new();
    view! {
        <button
            class="attach"
            aria-label="Add pictures"
            title="Add pictures (you can also paste or drop them)"
            on:click=move |_| {
                if let Some(i) = input.get() {
                    i.click();
                }
            }
        >
            <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
                <path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" />
            </svg>
        </button>
        <input
            type="file"
            accept="image/png,image/jpeg,image/gif,image/webp"
            multiple
            hidden
            node_ref=input
            on:change:target=move |ev| {
                let el = ev.target();
                tray.add_files(el.files());
                el.set_value("");
            }
        />
    }
}

/// Pictures sent with a message, shown in its bubble.
#[component]
pub fn SentPictures(urls: Vec<String>) -> impl IntoView {
    (!urls.is_empty()).then(|| {
        view! {
            <div class="sent-pictures">
                {urls.into_iter().map(|u| view! { <img src=u alt="Picture you sent" /> }).collect_view()}
            </div>
        }
    })
}
