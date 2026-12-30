//! The solar system view: a project's star, the planets its helpers build, and the helpers' ships.
//!
//! One view, no minimap. Scroll out and the whole system turns into glowing dots in motion;
//! scroll in for color and detail; zoom all the way in and the view tilts into a slight 2.5D look.
//! Drag to move around, double-click a planet to follow it.
//!
//! Each helper flies a ship. While a helper works on a planet a tether glows between them; when a
//! helper needs the user's OK, their ship sends up a flare. A helper's idea arrives as a rocket
//! with a question mark.

use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use leptos::html;
use leptos::prelude::*;
use serde::Deserialize;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::CanvasRenderingContext2d as Ctx;

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub(crate) struct PlanetData {
    pub id: String,
    pub helper: String,
    pub builder: String,
    pub name: String,
    pub feature: String,
    pub kind: String,
    pub color: String,
    pub distance: u8,
    pub gravity: String,
    pub habitable: bool,
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub(crate) struct SuggestionData {
    pub id: String,
    pub helper: String,
    pub builder: String,
    pub idea: String,
    #[serde(default)]
    pub why: Option<String>,
    pub state: String,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub(crate) struct SystemData {
    pub star: String,
    pub orbits: u64,
    /// Every token spent on the project.
    #[serde(default)]
    pub tokens: u64,
    pub habitability: u8,
    pub planets: Vec<PlanetData>,
    pub suggestions: Vec<SuggestionData>,
    pub offer_suggestions: bool,
}

/// A helper's ship.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct ShipData {
    pub id: String,
    pub name: String,
    pub hue: u16,
    pub working: bool,
    pub waiting: bool,
    pub specialty: Option<String>,
}

/// What the user clicked.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Hit {
    Star,
    Planet(String),
    Ship(String),
    Rocket(String),
}

/// Star types, in words for the screen.
pub(crate) fn star_title(kind: &str) -> &'static str {
    match kind {
        "ordered" => "Ordered system",
        "anti_ordered" => "Anti-Ordered system",
        "mixed" => "Mixed system",
        "binary" => "Binary system",
        "multi" => "Multi-Star system",
        "collapsed" => "Collapsed star",
        _ => "Normal system",
    }
}

pub(crate) fn star_detail(kind: &str) -> &'static str {
    match kind {
        "ordered" => "Planets grow larger the farther out they orbit.",
        "anti_ordered" => "Planets get smaller the farther out they orbit.",
        "mixed" => "Planet sizes follow no pattern at all.",
        "binary" => "Two suns circle each other at the center.",
        "multi" => "Three suns share the center.",
        "collapsed" => "A rare one: a black hole sits at the center.",
        _ => "Neighboring planets are alike in size, like most real systems.",
    }
}

// ---------- Colors and small math ----------

type Rgb = (f64, f64, f64);

fn hsl(h: f64, s: f64, l: f64) -> Rgb {
    let h = h.rem_euclid(360.0) / 360.0;
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |mut t: f64| {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0))
}

fn hex(c: &str) -> Rgb {
    let c = c.trim_start_matches('#');
    let v = u32::from_str_radix(c, 16).unwrap_or(0x8fb8ff);
    (((v >> 16) & 255) as f64 / 255.0, ((v >> 8) & 255) as f64 / 255.0, (v & 255) as f64 / 255.0)
}

fn rgba(c: Rgb, a: f64) -> String {
    format!("rgba({},{},{},{:.3})", (c.0 * 255.0) as u8, (c.1 * 255.0) as u8, (c.2 * 255.0) as u8, a.clamp(0.0, 1.0))
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

const WHITE: Rgb = (1.0, 1.0, 1.0);
const BLACK: Rgb = (0.0, 0.0, 0.0);
const FLARE: Rgb = (1.0, 0.68, 0.28);
const FONT: &str = "\"Outfit\", \"Segoe UI Variable\", \"Segoe UI\", system-ui, sans-serif";

fn hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// A number from 0 to 1 that is always the same for the same text and salt.
fn unit(s: &str, salt: u64) -> f64 {
    let h = hash(s).wrapping_add(salt.wrapping_mul(0x9E3779B97F4A7C15));
    let h = (h ^ (h >> 31)).wrapping_mul(0xBF58476D1CE4E5B9);
    ((h >> 11) as f64) / ((1u64 << 53) as f64)
}

fn smooth(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---------- Layout ----------

/// How far out an orbit at a given distance (1-10) sits, in world units.
fn orbit_radius(distance: u8) -> f64 {
    120.0 + distance as f64 * 54.0
}

/// A planet's size from the work spent on it, before the star type shapes it.
fn work_radius(tokens: u64) -> f64 {
    11.0 + 8.0 * (1.0 + tokens as f64 / 2000.0).log10()
}

struct Body {
    id: String,
    helper: String,
    a: f64,
    e: f64,
    arg: f64,
    phase: f64,
    omega: f64,
    radius: f64,
    color: Rgb,
}

impl Body {
    fn at(&self, t: f64) -> (f64, f64) {
        let th = self.phase + self.omega * t;
        let r = self.a * (1.0 - self.e * self.e) / (1.0 + self.e * th.cos());
        let ang = th + self.arg;
        (r * ang.cos(), r * ang.sin())
    }
}

fn layout(data: &SystemData) -> Vec<Body> {
    let star = data.star.as_str();
    let mean = if data.planets.is_empty() {
        8.0
    } else {
        data.planets.iter().map(|p| work_radius(p.tokens)).sum::<f64>() / data.planets.len() as f64
    };
    // Every planet gets a ring of its own, far enough from the last one that neither the planets
    // nor their names run into each other, however long the project gets. Closer distances first.
    let mut order: Vec<usize> = (0..data.planets.len()).collect();
    order.sort_by_key(|&i| (data.planets[i].distance, i));
    let sizes: Vec<f64> = data.planets.iter().map(|p| planet_radius(star, mean, p)).collect();
    let mut rings = vec![0.0_f64; data.planets.len()];
    let mut last = None::<(f64, f64)>;
    for i in order {
        let base = orbit_radius(data.planets[i].distance);
        let a = match last {
            Some((a, r)) => base.max(a + r + sizes[i] + RING_GAP),
            None => base,
        };
        rings[i] = a;
        last = Some((a, sizes[i]));
    }
    data.planets
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (a, radius) = (rings[i], sizes[i]);
            let e = match star {
                "ordered" => 0.0,
                "mixed" => unit(&p.id, 1) * 0.16,
                _ => unit(&p.id, 1) * 0.08,
            };
            Body {
                id: p.id.clone(),
                helper: p.helper.clone(),
                a,
                e,
                arg: unit(&p.id, 2) * TAU,
                phase: unit(&p.id, 3) * TAU,
                // Faster close in, slower far out.
                omega: 0.21 * (a / 200.0).powf(-1.5),
                radius,
                color: hex(&p.color),
            }
        })
        .collect()
}

/// Empty space between one planet's ring and the next, on top of the two planets' own sizes.
const RING_GAP: f64 = 34.0;

/// A planet's size once the star type and its gravity have shaped it.
fn planet_radius(star: &str, mean: f64, p: &PlanetData) -> f64 {
    let raw = work_radius(p.tokens);
    let d = (p.distance.clamp(1, 10) - 1) as f64;
    let radius = match star {
        "ordered" => raw * (0.62 + 0.075 * d),
        "anti_ordered" => raw * (1.3 - 0.075 * d),
        "normal" => raw * 0.45 + mean * 0.55,
        _ => raw,
    };
    radius
        * match p.gravity.as_str() {
            "high" => 1.1,
            "low" => 0.92,
            _ => 1.0,
        }
}

/// Where the suns are and how big, in world units.
fn suns(star: &str, hue: f64, t: f64) -> Vec<(f64, f64, f64, Rgb)> {
    let main = hsl(hue, 0.9, 0.74);
    match star {
        "binary" => {
            let a = t * 0.45;
            vec![
                (a.cos() * 32.0, a.sin() * 32.0, 30.0, main),
                (-a.cos() * 42.0, -a.sin() * 42.0, 23.0, hsl(hue + 150.0, 0.85, 0.7)),
            ]
        }
        "multi" => (0..3)
            .map(|i| {
                let a = t * 0.38 + i as f64 * TAU / 3.0;
                let r = [27.0, 21.0, 17.0][i];
                (a.cos() * 48.0, a.sin() * 48.0, r, [main, hsl(hue + 120.0, 0.85, 0.72), hsl(hue - 110.0, 0.85, 0.7)][i])
            })
            .collect(),
        "collapsed" => vec![(0.0, 0.0, 28.0, main)],
        _ => vec![(0.0, 0.0, 44.0, main)],
    }
}

// ---------- Camera ----------

struct Cam {
    x: f64,
    y: f64,
    /// Zoom compared to "the whole system fits".
    zoom: f64,
    /// Where the camera is easing to, when it moves by itself.
    goal: Option<(f64, f64, f64)>,
    follow: Option<String>,
}

const MIN_ZOOM: f64 = 0.28;
const MAX_ZOOM: f64 = 5.0;

/// One frame's projection from the world to the screen.
#[derive(Clone, Copy)]
struct View {
    cx: f64,
    cy: f64,
    scale: f64,
    /// How much the view is squashed vertically by the tilt (1 = straight down).
    k: f64,
    tilt: f64,
    /// 0 at the dots-only zoom, 1 at full detail.
    detail: f64,
    camx: f64,
    camy: f64,
}

impl View {
    fn screen(&self, x: f64, y: f64) -> (f64, f64) {
        (self.cx + (x - self.camx) * self.scale, self.cy + (y - self.camy) * self.scale * self.k)
    }
    fn world(&self, sx: f64, sy: f64) -> (f64, f64) {
        (self.camx + (sx - self.cx) / self.scale, self.camy + (sy - self.cy) / (self.scale * self.k))
    }
}

/// 0 when zoomed all the way out, 1 when zoomed all the way in.
fn zoom_level(zoom: f64) -> f64 {
    ((zoom / MIN_ZOOM).ln() / (MAX_ZOOM / MIN_ZOOM).ln()).clamp(0.0, 1.0)
}

struct State {
    /// The system and where its planets orbit, worked out once each time the system changes
    /// (not on every frame: a long project has a lot of planets).
    data: Option<Rc<SystemData>>,
    bodies: Rc<Vec<Body>>,
    ships: Vec<ShipData>,
    hue: f64,
    panel: bool,
    selected: Option<String>,
    cam: Cam,
    shift: f64,
    mouse: Option<(f64, f64)>,
    drag: Option<(f64, f64, f64)>,
    hits: Vec<(Hit, f64, f64, f64)>,
    rockets: HashMap<String, f64>,
    view: Option<View>,
    time: f64,
    reset_seen: u32,
}

impl State {
    fn hit_at(&self, x: f64, y: f64) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .find(|(_, hx, hy, r)| (x - hx).powi(2) + (y - hy).powi(2) <= r * r)
            .map(|(h, ..)| h.clone())
    }

    fn system_radius(&self) -> f64 {
        let far = self.bodies.iter().map(|b| b.a * (1.0 + b.e) + b.radius).fold(0.0_f64, f64::max);
        far.max(orbit_radius(4)) + 40.0
    }

    /// How far in the view can zoom: further for a big system, so its planets can still fill the screen.
    fn max_zoom(&self) -> f64 {
        MAX_ZOOM * (self.system_radius() / (orbit_radius(10) + 40.0)).max(1.0)
    }
}

#[component]
pub fn SolarSystem(
    #[prop(into)] system: Signal<Option<SystemData>>,
    #[prop(into)] ships: Signal<Vec<ShipData>>,
    #[prop(into)] hue: Signal<u16>,
    #[prop(into)] panel_open: Signal<bool>,
    #[prop(into)] selected: Signal<Option<String>>,
    /// Bumped to fit the whole system back in view.
    #[prop(into)]
    reset: Signal<u32>,
    on_hit: Callback<Hit>,
) -> impl IntoView {
    let canvas_ref = NodeRef::<html::Canvas>::new();
    let state = Rc::new(RefCell::new(State {
        data: None,
        bodies: Rc::new(Vec::new()),
        ships: Vec::new(),
        hue: 200.0,
        panel: false,
        selected: None,
        cam: Cam { x: 0.0, y: 0.0, zoom: 1.0, goal: None, follow: None },
        shift: 0.0,
        mouse: None,
        drag: None,
        hits: Vec::new(),
        rockets: HashMap::new(),
        view: None,
        // Clock time, so planets keep orbiting while the project is closed.
        time: (js_sys::Date::now() / 1000.0) % 1.0e7,
        reset_seen: 0,
    }));

    {
        let state = state.clone();
        Effect::new(move |_| {
            let mut s = state.borrow_mut();
            let data = system.get();
            s.bodies = Rc::new(data.as_ref().map(layout).unwrap_or_default());
            s.data = data.map(Rc::new);
            s.ships = ships.get();
            s.hue = hue.get() as f64;
            s.panel = panel_open.get();
            s.selected = selected.get();
            let r = reset.get();
            if r != s.reset_seen {
                s.reset_seen = r;
                s.cam.follow = None;
                s.cam.goal = Some((0.0, 0.0, 1.0));
            }
        });
    }

    let alive = Arc::new(AtomicBool::new(true));
    {
        let alive = alive.clone();
        on_cleanup(move || alive.store(false, Ordering::Relaxed));
    }
    let started = StoredValue::new(false);
    Effect::new(move |_| {
        let Some(canvas) = canvas_ref.get() else { return };
        if started.get_value() {
            return;
        }
        started.set_value(true);
        start(canvas, state.clone(), alive.clone(), on_hit);
    });

    view! { <canvas class="system-canvas" node_ref=canvas_ref></canvas> }
}

fn listen<E: JsCast + wasm_bindgen::convert::FromWasmAbi + 'static>(target: &web_sys::EventTarget, name: &str, f: impl FnMut(E) + 'static) {
    let cb = Closure::<dyn FnMut(E)>::new(f);
    let _ = target.add_event_listener_with_callback(name, cb.as_ref().unchecked_ref());
    cb.forget();
}

fn local_point(canvas: &web_sys::HtmlCanvasElement, x: i32, y: i32) -> (f64, f64) {
    let rect = canvas.get_bounding_client_rect();
    (x as f64 - rect.left(), y as f64 - rect.top())
}

fn start(canvas: web_sys::HtmlCanvasElement, state: Rc<RefCell<State>>, alive: Arc<AtomicBool>, on_hit: Callback<Hit>) {
    let Some(ctx) = canvas.get_context("2d").ok().flatten().and_then(|c| c.dyn_into::<Ctx>().ok()) else { return };
    let target: web_sys::EventTarget = canvas.clone().into();

    // Scroll to zoom, keeping the spot under the mouse in place.
    {
        let (state, canvas) = (state.clone(), canvas.clone());
        listen(&target, "wheel", move |e: web_sys::WheelEvent| {
            e.prevent_default();
            let mut s = state.borrow_mut();
            let Some(v) = s.view else { return };
            let (mx, my) = local_point(&canvas, e.client_x(), e.client_y());
            let step = if e.delta_mode() == 1 { e.delta_y() * 16.0 } else { e.delta_y() };
            let new_zoom = (s.cam.zoom * (-step * 0.0016).exp()).clamp(MIN_ZOOM, s.max_zoom());
            let (wx, wy) = v.world(mx, my);
            let ratio = new_zoom / s.cam.zoom;
            s.cam.zoom = new_zoom;
            s.cam.goal = None;
            if s.cam.follow.is_none() {
                // Keep (wx, wy) under the mouse.
                s.cam.x = wx - (wx - s.cam.x) / ratio;
                s.cam.y = wy - (wy - s.cam.y) / ratio;
            }
        });
    }
    {
        let (state, canvas) = (state.clone(), canvas.clone());
        listen(&target, "pointerdown", move |e: web_sys::PointerEvent| {
            if e.button() != 0 {
                return;
            }
            let _ = canvas.set_pointer_capture(e.pointer_id());
            let p = local_point(&canvas, e.client_x(), e.client_y());
            state.borrow_mut().drag = Some((p.0, p.1, 0.0));
        });
    }
    {
        let (state, canvas) = (state.clone(), canvas.clone());
        listen(&target, "pointermove", move |e: web_sys::PointerEvent| {
            let (x, y) = local_point(&canvas, e.client_x(), e.client_y());
            let mut s = state.borrow_mut();
            s.mouse = Some((x, y));
            let Some((lx, ly, moved)) = s.drag else { return };
            let Some(v) = s.view else { return };
            let (dx, dy) = (x - lx, y - ly);
            let moved = moved + dx.abs() + dy.abs();
            s.drag = Some((x, y, moved));
            if moved > 4.0 {
                s.cam.follow = None;
                s.cam.goal = None;
                s.cam.x -= dx / v.scale;
                s.cam.y -= dy / (v.scale * v.k);
            }
        });
    }
    {
        let (state, canvas) = (state.clone(), canvas.clone());
        listen(&target, "pointerup", move |e: web_sys::PointerEvent| {
            let (x, y) = local_point(&canvas, e.client_x(), e.client_y());
            let hit = {
                let mut s = state.borrow_mut();
                let Some((_, _, moved)) = s.drag.take() else { return };
                if moved > 4.0 {
                    return;
                }
                s.hit_at(x, y)
            };
            if let Some(hit) = hit {
                on_hit.run(hit);
            }
        });
    }
    {
        let state = state.clone();
        listen(&target, "pointerleave", move |_: web_sys::PointerEvent| {
            let mut s = state.borrow_mut();
            s.mouse = None;
        });
    }
    // Double-click a planet to fly in and follow it; double-click empty space to zoom in there.
    {
        let (state, canvas) = (state.clone(), canvas.clone());
        listen(&target, "dblclick", move |e: web_sys::MouseEvent| {
            let (x, y) = local_point(&canvas, e.client_x(), e.client_y());
            let mut s = state.borrow_mut();
            let zoom = (s.cam.zoom * 2.4).clamp(3.0, s.max_zoom());
            match s.hit_at(x, y) {
                Some(Hit::Planet(id)) => {
                    s.cam.follow = Some(id);
                    s.cam.goal = Some((s.cam.x, s.cam.y, zoom));
                }
                _ => {
                    let Some(v) = s.view else { return };
                    let (wx, wy) = v.world(x, y);
                    s.cam.follow = None;
                    let zoom = (s.cam.zoom * 2.0).min(s.max_zoom());
                    s.cam.goal = Some((wx, wy, zoom));
                }
            }
        });
    }

    let reduced = web_sys::window()
        .and_then(|w| w.match_media("(prefers-reduced-motion: reduce)").ok().flatten())
        .is_some_and(|m| m.matches());

    let frame: Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>> = Rc::new(RefCell::new(None));
    let next = frame.clone();
    let mut size = (0u32, 0u32);
    let mut last = None::<f64>;
    let mut drawn = 0.0_f64;
    // How long a frame takes to draw, smoothed, in milliseconds.
    let mut cost = 0.0_f64;
    let mut heavy = false;
    *frame.borrow_mut() = Some(Closure::new(move |now: f64| {
        if !alive.load(Ordering::Relaxed) {
            // The view closed: let the loop go.
            next.borrow_mut().take();
            return;
        }
        // A system that takes long to draw is drawn half as often, so the rest of Arcmin stays quick.
        let resting = heavy && now - drawn < 30.0;
        if resting || !crate::pace::due(&mut drawn, now) {
            if let Some(cb) = next.borrow().as_ref() {
                let _ = web_sys::window().unwrap().request_animation_frame(cb.as_ref().unchecked_ref());
            }
            return;
        }
        let dt = last.map(|l| ((now - l) / 1000.0).min(0.1)).unwrap_or(0.016);
        last = Some(now);
        let w = canvas.client_width() as f64;
        let h = canvas.client_height() as f64;
        if w > 0.0 && h > 0.0 {
            let dpr = web_sys::window().map(|w| w.device_pixel_ratio()).unwrap_or(1.0).max(1.0);
            let want = ((w * dpr) as u32, (h * dpr) as u32);
            if want != size {
                canvas.set_width(want.0);
                canvas.set_height(want.1);
                size = want;
            }
            let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
            let mut s = state.borrow_mut();
            s.time += dt * if reduced { 0.2 } else { 1.0 };
            let began = js_sys::Date::now();
            draw(&ctx, &mut s, w, h, dt, &canvas);
            cost = cost * 0.9 + (js_sys::Date::now() - began) * 0.1;
            heavy = if heavy { cost > 5.0 } else { cost > 9.0 };
        }
        if let Some(cb) = next.borrow().as_ref() {
            let _ = web_sys::window().unwrap().request_animation_frame(cb.as_ref().unchecked_ref());
        }
    }));
    let first = frame.borrow().as_ref().map(|cb| web_sys::window().unwrap().request_animation_frame(cb.as_ref().unchecked_ref()));
    drop(first);
}

// ---------- Drawing ----------

fn circle(ctx: &Ctx, x: f64, y: f64, r: f64) {
    ctx.begin_path();
    let _ = ctx.arc(x, y, r.max(0.01), 0.0, TAU);
}

fn glow(ctx: &Ctx, x: f64, y: f64, r: f64, color: Rgb, a: f64) {
    if let Ok(g) = ctx.create_radial_gradient(x, y, 0.0, x, y, r.max(0.1)) {
        let _ = g.add_color_stop(0.0, &rgba(color, a));
        let _ = g.add_color_stop(0.35, &rgba(color, a * 0.35));
        let _ = g.add_color_stop(1.0, &rgba(color, 0.0));
        ctx.set_fill_style_canvas_gradient(&g);
        circle(ctx, x, y, r);
        ctx.fill();
    }
}

fn draw(ctx: &Ctx, s: &mut State, w: f64, h: f64, dt: f64, canvas: &web_sys::HtmlCanvasElement) {
    ctx.clear_rect(0.0, 0.0, w, h);
    let t = s.time;
    let Some(data) = s.data.clone() else {
        s.hits.clear();
        return;
    };
    let bodies = s.bodies.clone();

    // Leave room for the conversation panel when it's open.
    let panel = if s.panel && w > 880.0 { 440.0_f64.min(w * 0.45) } else { 0.0 };
    s.shift += (panel - s.shift) * (1.0 - (-dt * 8.0).exp());
    let view_w = w - s.shift;
    let fit = (view_w.min(h) * 0.5 - 40.0).max(120.0) / s.system_radius();

    // The camera eases to where it was sent, or follows a planet.
    if let Some(id) = s.cam.follow.clone() {
        if let Some(b) = bodies.iter().find(|b| b.id == id) {
            let (px, py) = b.at(t);
            let ease = 1.0 - (-dt * 6.0).exp();
            s.cam.x += (px - s.cam.x) * ease;
            s.cam.y += (py - s.cam.y) * ease;
        } else {
            s.cam.follow = None;
        }
    }
    if let Some((gx, gy, gz)) = s.cam.goal {
        let ease = 1.0 - (-dt * 5.0).exp();
        if s.cam.follow.is_none() {
            s.cam.x += (gx - s.cam.x) * ease;
            s.cam.y += (gy - s.cam.y) * ease;
        }
        s.cam.zoom += (gz - s.cam.zoom) * ease;
        if (gz - s.cam.zoom).abs() < 0.002 && (s.cam.follow.is_some() || ((gx - s.cam.x).abs() < 0.5 && (gy - s.cam.y).abs() < 0.5)) {
            s.cam.goal = None;
        }
    }

    let level = zoom_level(s.cam.zoom);
    let tilt = smooth(0.6, 1.0, level) * 0.95;
    let v = View {
        cx: view_w * 0.5,
        cy: h * 0.5,
        scale: fit * s.cam.zoom,
        k: tilt.cos(),
        tilt,
        detail: smooth(0.2, 0.36, level),
        camx: s.cam.x,
        camy: s.cam.y,
    };
    s.view = Some(v);
    let mut hits: Vec<(Hit, f64, f64, f64)> = Vec::new();

    // A faint haze around the system, and the habitable zone.
    let (ox, oy) = v.screen(0.0, 0.0);
    let star_rgb = hsl(s.hue, 0.9, 0.7);
    let _ = ctx.set_global_composite_operation("lighter");
    glow(ctx, ox, oy, s.system_radius() * v.scale * 1.1, star_rgb, 0.07);
    let _ = ctx.set_global_composite_operation("source-over");
    {
        let inner = orbit_radius(3) - 20.0;
        let outer = orbit_radius(6) + 20.0;
        ctx.set_stroke_style_str(&rgba((0.35, 1.0, 0.7), 0.035 + 0.02 * v.detail));
        ctx.set_line_width((outer - inner) * v.scale);
        ctx.begin_path();
        let mid = (inner + outer) * 0.5 * v.scale;
        let _ = ctx.ellipse(ox, oy, mid, mid * v.k, 0.0, 0.0, TAU);
        ctx.stroke();
    }

    // Orbits: each one a single ellipse, drawn in the system's own space.
    let dashed = js_sys::Array::of2(&JsValue::from_f64(4.0), &JsValue::from_f64(6.0));
    let solid = js_sys::Array::new();
    // With a great many planets the rings fade a little, so they don't turn into a solid disc.
    let crowd = (40.0 / bodies.len().max(1) as f64).clamp(0.45, 1.0);
    for (b, p) in bodies.iter().zip(&data.planets) {
        let mine = s.selected.as_deref() == Some(b.helper.as_str());
        let alpha = if mine { 0.38 } else { (0.12 + 0.08 * v.detail) * crowd };
        let color = mix(b.color, WHITE, 0.45);
        ctx.set_stroke_style_str(&rgba(color, alpha));
        ctx.set_line_width(if mine { 1.6 } else { 1.0 });
        if !p.done {
            let _ = ctx.set_line_dash(&dashed);
            ctx.set_line_dash_offset(-t * 10.0);
        }
        // The star sits at one focus; the center is a little way back along the orbit's long axis.
        let (cx, cy) = (-b.a * b.e * b.arg.cos(), -b.a * b.e * b.arg.sin());
        ctx.save();
        let _ = ctx.translate(ox, oy);
        let _ = ctx.scale(v.scale, v.scale * v.k);
        ctx.begin_path();
        let _ = ctx.ellipse(cx, cy, b.a, b.a * (1.0 - b.e * b.e).sqrt(), b.arg, 0.0, TAU);
        ctx.restore();
        ctx.stroke();
        if !p.done {
            let _ = ctx.set_line_dash(&solid);
        }
    }

    // Planets and suns, back to front when the view is tilted.
    let mut placed: Vec<(usize, f64, f64, f64)> = bodies
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let (x, y) = b.at(t);
            let (sx, sy) = v.screen(x, y);
            // A touch of perspective: nearer planets look a little bigger when tilted.
            let depth = 1.0 + (sy - oy) / (s.system_radius() * v.scale).max(1.0) * 0.18 * v.tilt.sin();
            (i, sx, sy, b.radius * v.scale * depth)
        })
        .collect();
    placed.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
    let sun_list = suns(&data.star, s.hue, t);
    let mut suns_drawn = false;
    let draw_suns = |ctx: &Ctx, hits: &mut Vec<(Hit, f64, f64, f64)>| {
        for &(x, y, r, color) in &sun_list {
            let (sx, sy) = v.screen(x, y);
            let rr = (r * v.scale).max(4.0);
            if data.star == "collapsed" {
                draw_black_hole(ctx, sx, sy, rr, color, t, v);
            } else {
                draw_sun(ctx, sx, sy, rr, color, t);
            }
            hits.push((Hit::Star, sx, sy, rr * 1.4));
        }
    };
    // Where each planet is on screen, in the order the system lists them.
    let mut positions = vec![(0.0_f64, 0.0_f64, 0.0_f64); bodies.len()];
    for &(i, sx, sy, r) in &placed {
        if !suns_drawn && (v.tilt < 0.05 || sy > oy) {
            draw_suns(ctx, &mut hits);
            suns_drawn = true;
        }
        let p = &data.planets[i];
        let b = &bodies[i];
        positions[i] = (sx, sy, r);
        // Nothing to draw or click for a planet that is off the screen.
        let reach = r * 3.0 + 40.0;
        if sx < -reach || sx > w + reach || sy < -reach || sy > h + reach {
            continue;
        }
        draw_planet(ctx, p, b, sx, sy, r, ox, oy, t, v);
        hits.push((Hit::Planet(p.id.clone()), sx, sy, r.max(9.0) + 4.0));
    }
    if !suns_drawn {
        draw_suns(ctx, &mut hits);
    }

    // Labels, once there's room for them.
    if v.detail > 0.6 {
        ctx.set_text_align("center");
        // Only planets big enough on screen to read, and on screen at all: the rest get their
        // names as the user zooms in, or on hover. One pass per kind of line, so the lettering
        // is set once instead of once per planet.
        let shown: Vec<(&PlanetData, f64, f64, f64)> = data
            .planets
            .iter()
            .zip(&positions)
            .filter(|(p, &(sx, sy, r))| (r >= LABEL_FROM || !p.done) && sx > -120.0 && sx < w + 120.0 && sy > -60.0 && sy < h + 20.0)
            .map(|(p, &(sx, sy, r))| (p, sx, sy, r.max(2.5)))
            .collect();
        let fade = (v.detail - 0.6) / 0.4;
        ctx.set_font(&format!("600 {}px {FONT}", if level > 0.6 { 13 } else { 11 }));
        ctx.set_fill_style_str(&rgba(WHITE, 0.82 * fade));
        for &(p, sx, sy, r) in &shown {
            let _ = ctx.fill_text(&p.name, sx, sy + r + 16.0);
        }
        let names = level > 0.62;
        if names {
            ctx.set_font(&format!("400 11px {FONT}"));
            ctx.set_fill_style_str(&rgba((0.66, 0.7, 0.84), 0.75));
            for &(p, sx, sy, r) in &shown {
                let _ = ctx.fill_text(&p.builder, sx, sy + r + 30.0);
            }
        }
        ctx.set_font(&format!("600 11px {FONT}"));
        ctx.set_fill_style_str(&rgba((0.55, 0.95, 0.85), 0.85 * fade));
        for &(p, sx, sy, r) in &shown {
            let _ = ctx.fill_text(&short_tokens(p.tokens), sx, sy + r + if names { 44.0 } else { 30.0 });
        }
    }

    // The project's total, on a pill under the star.
    {
        let total = data.tokens.max(data.planets.iter().map(|p| p.tokens).sum());
        let extent = sun_list
            .iter()
            .map(|&(x, y, r, _)| {
                let (_, sy) = v.screen(x, y);
                sy - oy + (r * v.scale).max(4.0) * 1.15
            })
            .fold(0.0_f64, f64::max);
        let text = short_tokens(total);
        ctx.set_font(&format!("600 12px {FONT}"));
        ctx.set_text_align("center");
        let w = ctx.measure_text(&text).map(|m| m.width()).unwrap_or(60.0) + 20.0;
        let (px, py) = (ox, oy + extent + 14.0);
        ctx.set_fill_style_str("rgba(6, 9, 22, 0.72)");
        ctx.set_stroke_style_str(&rgba(mix(star_rgb, WHITE, 0.4), 0.45));
        ctx.set_line_width(1.0);
        round_rect(ctx, px - w / 2.0, py - 11.0, w, 22.0, 11.0);
        ctx.fill();
        ctx.stroke();
        ctx.set_fill_style_str(&rgba(mix(star_rgb, WHITE, 0.6), 0.95));
        ctx.set_text_baseline("middle");
        let _ = ctx.fill_text(&text, px, py + 0.5);
        ctx.set_text_baseline("alphabetic");
    }

    // Ships, tethers and flares.
    let mut parked = 0;
    for (n, ship) in s.ships.iter().enumerate() {
        let color = hsl(ship.hue as f64, 0.85, 0.66);
        let planet = data.planets.iter().position(|p| p.helper == ship.id && !p.done).map(|i| positions[i]);
        let seed = unit(&ship.id, 9) * TAU;
        let (x, y, heading) = match planet {
            Some((px, py, pr)) => {
                let d = pr + 14.0 + 6.0 * v.detail;
                let a = seed + t * 1.1;
                (px + a.cos() * d, py + a.sin() * d * v.k.max(0.6), a + PI / 2.0)
            }
            None => {
                let ring = 96.0 + parked as f64 * 18.0;
                parked += 1;
                let a = seed + t * 0.35;
                let (sx, sy) = v.screen(a.cos() * ring, a.sin() * ring);
                (sx, sy, a + PI / 2.0)
            }
        };
        if let (Some((px, py, pr)), true) = (planet, ship.working || ship.waiting) {
            draw_tether(ctx, x, y, px, py, pr, color, t, n);
        }
        let size = (7.0 * v.scale.sqrt() * 1.4).clamp(5.0, 13.0);
        draw_ship(ctx, x, y, heading, size, color, ship.working, t);
        hits.push((Hit::Ship(ship.id.clone()), x, y, size + 8.0));
        if ship.waiting {
            let fr = draw_flare(ctx, x, y, t, w, h);
            hits.push((Hit::Ship(ship.id.clone()), fr.0, fr.1, 26.0));
        }
        if v.detail > 0.6 && level > 0.5 {
            ctx.set_font(&format!("600 11px {FONT}"));
            ctx.set_text_align("left");
            ctx.set_fill_style_str(&rgba(mix(color, WHITE, 0.4), 0.9));
            let _ = ctx.fill_text(&ship.name, x + size + 6.0, y - size);
        }
    }

    // Rockets: a helper's idea flies in from the right and waits with a question mark.
    let open: Vec<&SuggestionData> = data.suggestions.iter().filter(|x| x.state == "open").collect();
    s.rockets.retain(|id, _| open.iter().any(|x| &x.id == id));
    for (i, sug) in open.iter().enumerate() {
        let born = *s.rockets.entry(sug.id.clone()).or_insert(t);
        let age = t - born;
        let fly = smooth(0.0, 2.4, age);
        let hx = view_w - 70.0 - i as f64 * 74.0;
        let hy = 86.0 + (t * 1.6 + i as f64).sin() * 5.0;
        let x = hx + (1.0 - fly) * (w - hx + 120.0);
        let y = hy + (1.0 - fly) * 160.0 * (1.0 - fly);
        draw_rocket(ctx, x, y, t, fly);
        hits.push((Hit::Rocket(sug.id.clone()), x, y, 30.0));
    }

    s.hits = hits;
    // For testing in development builds: where everything is on screen.
    #[cfg(debug_assertions)]
    {
        let list: Vec<String> = s
            .hits
            .iter()
            .map(|(h, x, y, r)| {
                let name = match h {
                    Hit::Star => "star".to_string(),
                    Hit::Planet(id) => format!("planet:{id}"),
                    Hit::Ship(id) => format!("ship:{id}"),
                    Hit::Rocket(id) => format!("rocket:{id}"),
                };
                format!("[\"{name}\",{x:.0},{y:.0},{r:.0}]")
            })
            .collect();
        let _ = js_sys::Reflect::set(&js_sys::global(), &JsValue::from_str("__arcminHits"), &JsValue::from_str(&format!("[{}]", list.join(","))));
    }

    // What's under the mouse.
    let hover = s.mouse.and_then(|(mx, my)| s.hit_at(mx, my).map(|h| (h, mx, my)));
    let _ = web_sys::HtmlElement::style(canvas).set_property("cursor", if hover.is_some() { "pointer" } else if s.drag.is_some() { "grabbing" } else { "grab" });
    if let Some((hit, mx, my)) = hover {
        let lines: Vec<(String, bool)> = match hit {
            Hit::Star => vec![
                (star_title(&data.star).to_string(), true),
                (star_detail(&data.star).to_string(), false),
                (format!("{} spent on the whole project", short_tokens(data.tokens.max(data.planets.iter().map(|p| p.tokens).sum()))), false),
            ],
            Hit::Planet(id) => match data.planets.iter().find(|p| p.id == id) {
                Some(p) => {
                    let mut l = vec![(p.name.clone(), true), (p.feature.clone(), false)];
                    let state = if p.done { format!("Built by {}", p.builder) } else { format!("{} is building it", p.builder) };
                    l.push((state, false));
                    l.push((format!("{} of work", tokens_text(p.tokens)), false));
                    l
                }
                None => Vec::new(),
            },
            Hit::Ship(id) => match s.ships.iter().find(|x| x.id == id) {
                Some(x) => vec![
                    (
                        match &x.specialty {
                            Some(sp) => format!("{}'s ship \u{b7} {sp}", x.name),
                            None => format!("{}'s ship", x.name),
                        },
                        true,
                    ),
                    (
                        if x.waiting {
                            "Needs your OK. Click to answer.".to_string()
                        } else if x.working {
                            "Working. Click to watch.".to_string()
                        } else {
                            "Ready. Click to talk.".to_string()
                        },
                        false,
                    ),
                ],
                None => Vec::new(),
            },
            Hit::Rocket(id) => match data.suggestions.iter().find(|x| x.id == id) {
                Some(x) => vec![(format!("{} has an idea", x.builder), true), ("Click to see it".to_string(), false)],
                None => Vec::new(),
            },
        };
        if !lines.is_empty() {
            draw_tip(ctx, mx, my, &lines, w, h);
        }
    }
}

/// How big a planet must be on screen, in pixels across its radius, before its name is written under it.
const LABEL_FROM: f64 = 5.0;

/// A token count short enough for a label: 0 tokens, 950 tokens, 12k tokens, 1.4M tokens.
fn short_tokens(t: u64) -> String {
    if t >= 1_000_000 {
        format!("{:.1}M tokens", t as f64 / 1e6)
    } else if t >= 10_000 {
        format!("{}k tokens", t / 1000)
    } else if t >= 1000 {
        format!("{:.1}k tokens", t as f64 / 1000.0)
    } else {
        format!("{t} tokens")
    }
}

fn tokens_text(t: u64) -> String {
    if t >= 1_000_000 {
        format!("{:.1}M tokens", t as f64 / 1e6)
    } else if t >= 1000 {
        format!("{}k tokens", t / 1000)
    } else if t == 0 {
        "Just started, no tokens".into()
    } else {
        format!("{t} tokens")
    }
}

fn draw_sun(ctx: &Ctx, x: f64, y: f64, r: f64, color: Rgb, t: f64) {
    let _ = ctx.set_global_composite_operation("lighter");
    glow(ctx, x, y, r * 7.0, color, 0.22);
    glow(ctx, x, y, r * 2.6, mix(color, WHITE, 0.3), 0.5);
    // Slowly turning corona lobes.
    for i in 0..5 {
        let a = t * 0.08 * if i % 2 == 0 { 1.0 } else { -1.3 } + i as f64 * 1.3;
        let d = r * (0.5 + 0.15 * (t * 0.7 + i as f64).sin());
        glow(ctx, x + a.cos() * d, y + a.sin() * d, r * 1.7, color, 0.18);
    }
    let _ = ctx.set_global_composite_operation("source-over");
    if let Ok(g) = ctx.create_radial_gradient(x - r * 0.2, y - r * 0.2, 0.0, x, y, r) {
        let _ = g.add_color_stop(0.0, &rgba(WHITE, 1.0));
        let _ = g.add_color_stop(0.55, &rgba(mix(color, WHITE, 0.55), 1.0));
        let _ = g.add_color_stop(1.0, &rgba(color, 1.0));
        ctx.set_fill_style_canvas_gradient(&g);
        circle(ctx, x, y, r);
        ctx.fill();
    }
}

fn draw_black_hole(ctx: &Ctx, x: f64, y: f64, r: f64, color: Rgb, t: f64, v: View) {
    let disk_k = 0.32 + 0.25 * v.k;
    let _ = ctx.set_global_composite_operation("lighter");
    glow(ctx, x, y, r * 6.0, color, 0.16);
    // The accretion disk: streaks of hot gas swirling in.
    for i in 0..70 {
        let f = i as f64 / 70.0;
        let rad = r * (1.6 + 1.9 * ((f * 7.31).fract()));
        let a = f * TAU * 3.0 + t * (2.2 - rad / (r * 3.0));
        let (px, py) = (x + a.cos() * rad, y + a.sin() * rad * disk_k);
        let hot = mix(color, (1.0, 0.85, 0.6), 1.0 - (rad / (r * 3.5)).min(1.0));
        glow(ctx, px, py, r * 0.55, hot, 0.22);
    }
    let _ = ctx.set_global_composite_operation("source-over");
    // The shadow, then the bright photon ring around it.
    ctx.set_fill_style_str("#000");
    circle(ctx, x, y, r);
    ctx.fill();
    ctx.set_stroke_style_str(&rgba(mix(color, WHITE, 0.6), 0.9));
    ctx.set_line_width((r * 0.09).max(1.2));
    circle(ctx, x, y, r * 1.06);
    ctx.stroke();
    // The near side of the disk passes in front of the hole.
    ctx.set_stroke_style_str(&rgba(mix(color, (1.0, 0.85, 0.6), 0.5), 0.55));
    ctx.set_line_width(r * 0.35);
    ctx.begin_path();
    let _ = ctx.ellipse(x, y, r * 2.2, r * 2.2 * disk_k, 0.0, 0.15, PI - 0.15);
    ctx.stroke();
}

#[allow(clippy::too_many_arguments)]
fn draw_planet(ctx: &Ctx, p: &PlanetData, b: &Body, x: f64, y: f64, r: f64, ox: f64, oy: f64, t: f64, v: View) {
    let color = b.color;
    // Far out: a glowing dot in the planet's color.
    let dot = 1.0 - v.detail;
    if dot > 0.01 {
        let _ = ctx.set_global_composite_operation("lighter");
        glow(ctx, x, y, 11.0, color, 0.75 * dot);
        let _ = ctx.set_global_composite_operation("source-over");
        ctx.set_fill_style_str(&rgba(mix(color, WHITE, 0.5), dot));
        circle(ctx, x, y, 2.6);
        ctx.fill();
    }
    if v.detail < 0.01 {
        return;
    }
    let small = r < 4.5;
    let r = r.max(2.5);
    ctx.save();
    ctx.set_global_alpha(v.detail * if p.done { 1.0 } else { 0.55 + 0.45 * (p.tokens as f64 / 40000.0).min(1.0) });
    if small {
        // Too small on screen for its surface to show: a plain lit ball, which costs almost nothing.
        ctx.set_fill_style_str(&rgba(mix(color, WHITE, 0.15), 1.0));
        circle(ctx, x, y, r);
        ctx.fill();
        if !p.done {
            ctx.set_stroke_style_str(&rgba(mix(color, WHITE, 0.5), 0.5 + 0.3 * (t * 2.0).sin()));
            ctx.set_line_width(1.0);
            circle(ctx, x, y, r + 3.0);
            ctx.stroke();
        }
        ctx.restore();
        return;
    }

    // Light comes from the star.
    let (lx, ly) = {
        let (dx, dy) = (ox - x, oy - y);
        let d = (dx * dx + dy * dy).sqrt().max(0.001);
        (dx / d, dy / d)
    };

    if p.habitable {
        let _ = ctx.set_global_composite_operation("lighter");
        glow(ctx, x, y, r * 1.5, mix(color, (0.45, 0.95, 1.0), 0.6), 0.32);
        let _ = ctx.set_global_composite_operation("source-over");
    }
    if p.kind == "lava" {
        let _ = ctx.set_global_composite_operation("lighter");
        glow(ctx, x, y, r * 2.0, (1.0, 0.35, 0.1), 0.3 + 0.08 * (t * 2.0).sin());
        let _ = ctx.set_global_composite_operation("source-over");
    }
    let ring_tilt = -0.35 + unit(&p.id, 5) * 0.3;
    if p.kind == "ringed" {
        draw_ring(ctx, x, y, r, color, ring_tilt, true);
    }

    // The body, lit on the side facing the star.
    if let Ok(g) = ctx.create_radial_gradient(x + lx * r * 0.45, y + ly * r * 0.45, 0.0, x, y, r * 1.3) {
        let _ = g.add_color_stop(0.0, &rgba(mix(color, WHITE, 0.4), 1.0));
        let _ = g.add_color_stop(0.5, &rgba(color, 1.0));
        let _ = g.add_color_stop(1.0, &rgba(mix(color, BLACK, 0.7), 1.0));
        ctx.set_fill_style_canvas_gradient(&g);
        circle(ctx, x, y, r);
        ctx.fill();
    }

    // Surface detail, clipped to the planet.
    if r > 5.0 {
        ctx.save();
        circle(ctx, x, y, r);
        ctx.clip();
        let spin = t * 0.05 + unit(&p.id, 6);
        match p.kind.as_str() {
            "gas" | "ringed" => {
                for i in 0..7 {
                    let by = y - r + (i as f64 + 0.5) * r * 2.0 / 7.0 + (t * 0.4 + i as f64).sin() * r * 0.03;
                    let tone = if i % 2 == 0 { mix(color, WHITE, 0.35) } else { mix(color, BLACK, 0.3) };
                    ctx.set_fill_style_str(&rgba(tone, 0.28));
                    ctx.fill_rect(x - r, by - r * 0.09, r * 2.0, r * 0.18);
                }
            }
            "ocean" => {
                let land = mix((0.35, 0.7, 0.35), color, 0.25);
                for i in 0..4 {
                    let fx = ((unit(&p.id, 10 + i) + spin).fract() * 2.6 - 1.3) * r;
                    let fy = (unit(&p.id, 20 + i) * 1.4 - 0.7) * r;
                    ctx.set_fill_style_str(&rgba(land, 0.75));
                    ctx.begin_path();
                    let _ = ctx.ellipse(x + fx, y + fy, r * (0.22 + unit(&p.id, 30 + i) * 0.25), r * 0.16, 0.3, 0.0, TAU);
                    ctx.fill();
                }
            }
            "ice" => {
                ctx.set_fill_style_str(&rgba(WHITE, 0.7));
                ctx.begin_path();
                let _ = ctx.ellipse(x, y - r * 0.92, r * 0.7, r * 0.3, 0.0, 0.0, TAU);
                ctx.fill();
                ctx.begin_path();
                let _ = ctx.ellipse(x, y + r * 0.95, r * 0.55, r * 0.22, 0.0, 0.0, TAU);
                ctx.fill();
            }
            "lava" => {
                // Dark crust with glowing seams of lava between the plates.
                ctx.set_fill_style_str(&rgba(mix(color, BLACK, 0.55), 0.45));
                for i in 0..5 {
                    let fx = (unit(&p.id, 170 + i) * 1.6 - 0.8) * r;
                    let fy = (unit(&p.id, 180 + i) * 1.6 - 0.8) * r;
                    ctx.begin_path();
                    let _ = ctx.ellipse(x + fx, y + fy, r * (0.25 + unit(&p.id, 190 + i) * 0.2), r * (0.18 + unit(&p.id, 200 + i) * 0.14), unit(&p.id, 210 + i) * PI, 0.0, TAU);
                    ctx.fill();
                }
                let _ = ctx.set_global_composite_operation("lighter");
                let heat = 0.45 + 0.15 * (t * 2.2).sin();
                ctx.set_stroke_style_str(&rgba((1.0, 0.5, 0.12), heat));
                ctx.set_line_width((r * 0.03).max(0.8));
                for i in 0..7 {
                    let mut a = unit(&p.id, 40 + i) * TAU;
                    let mut d = unit(&p.id, 220 + i) * r * 0.8;
                    ctx.begin_path();
                    ctx.move_to(x + a.cos() * d, y + a.sin() * d);
                    for j in 0..4 {
                        a += (unit(&p.id, 230 + i * 4 + j) - 0.5) * 0.9;
                        d = (d + r * 0.18).min(r);
                        ctx.line_to(x + a.cos() * d, y + a.sin() * d);
                    }
                    ctx.stroke();
                }
                let _ = ctx.set_global_composite_operation("source-over");
            }
            "desert" => {
                ctx.set_stroke_style_str(&rgba(mix(color, WHITE, 0.3), 0.3));
                ctx.set_line_width((r * 0.05).max(0.8));
                for i in 0..6 {
                    let dy = (i as f64 - 2.5) * r * 0.32;
                    ctx.begin_path();
                    ctx.move_to(x - r, y + dy);
                    let _ = ctx.bezier_curve_to(x - r * 0.3, y + dy - r * 0.15, x + r * 0.3, y + dy + r * 0.15, x + r, y + dy);
                    ctx.stroke();
                }
            }
            "crystal" => {
                let _ = ctx.set_global_composite_operation("lighter");
                ctx.set_stroke_style_str(&rgba(mix(color, WHITE, 0.6), 0.45));
                ctx.set_line_width(1.0);
                for i in 0..6 {
                    let a = unit(&p.id, 50 + i) * TAU;
                    let c = unit(&p.id, 60 + i) * TAU;
                    ctx.begin_path();
                    ctx.move_to(x + a.cos() * r, y + a.sin() * r);
                    ctx.line_to(x + c.cos() * r * 0.3, y + c.sin() * r * 0.3);
                    ctx.line_to(x + (a + 1.4).cos() * r, y + (a + 1.4).sin() * r);
                    ctx.stroke();
                }
                let sparkle = 0.5 + 0.5 * (t * 2.3 + unit(&p.id, 7) * 9.0).sin();
                glow(ctx, x + lx * r * 0.4, y + ly * r * 0.4, r * 0.5, WHITE, 0.5 * sparkle);
                let _ = ctx.set_global_composite_operation("source-over");
            }
            _ => {
                // Rocky: a few craters.
                for i in 0..4 {
                    let fx = (unit(&p.id, 70 + i) * 1.4 - 0.7) * r;
                    let fy = (unit(&p.id, 80 + i) * 1.4 - 0.7) * r;
                    ctx.set_fill_style_str(&rgba(mix(color, BLACK, 0.35), 0.5));
                    circle(ctx, x + fx, y + fy, r * (0.1 + unit(&p.id, 90 + i) * 0.12));
                    ctx.fill();
                }
            }
        }
        // Night side.
        {
            let g = ctx.create_linear_gradient(x + lx * r, y + ly * r, x - lx * r, y - ly * r);
            let _ = g.add_color_stop(0.0, "rgba(0,0,10,0)");
            let _ = g.add_color_stop(0.55, "rgba(0,0,10,0.15)");
            let _ = g.add_color_stop(1.0, "rgba(0,0,12,0.7)");
            ctx.set_fill_style_canvas_gradient(&g);
            ctx.fill_rect(x - r, y - r, r * 2.0, r * 2.0);
        }
        ctx.restore();
    }

    if p.kind == "ringed" {
        draw_ring(ctx, x, y, r, color, ring_tilt, false);
    }

    // Moons for heavy planets.
    if p.gravity == "high" && r > 4.0 {
        for i in 0..2 {
            let a = t * (0.9 - i as f64 * 0.35) + unit(&p.id, 100 + i) * TAU;
            let d = r * (1.9 + i as f64 * 0.6);
            let (mx, my) = (x + a.cos() * d, y + a.sin() * d * v.k.max(0.45));
            let mr = (r * 0.12).max(1.4);
            let moon = mix(color, (0.78, 0.78, 0.82), 0.8);
            if let Ok(g) = ctx.create_radial_gradient(mx - mr * 0.35, my - mr * 0.35, 0.0, mx, my, mr * 1.2) {
                let _ = g.add_color_stop(0.0, &rgba(mix(moon, WHITE, 0.4), 1.0));
                let _ = g.add_color_stop(1.0, &rgba(mix(moon, BLACK, 0.6), 1.0));
                ctx.set_fill_style_canvas_gradient(&g);
            }
            circle(ctx, mx, my, mr);
            ctx.fill();
        }
    }

    // Still being built: dust swirling in.
    if !p.done {
        let _ = ctx.set_global_composite_operation("lighter");
        for i in 0..14 {
            let a = t * (0.8 + unit(&p.id, 110 + i) * 0.8) + unit(&p.id, 130 + i) * TAU;
            let d = r * (1.35 + unit(&p.id, 150 + i) * 0.7);
            glow(ctx, x + a.cos() * d, y + a.sin() * d * v.k.max(0.5), (r * 0.16).max(2.0), mix(color, WHITE, 0.4), 0.5);
        }
        let _ = ctx.set_global_composite_operation("source-over");
    }
    ctx.restore();
}

fn draw_ring(ctx: &Ctx, x: f64, y: f64, r: f64, color: Rgb, tilt: f64, back: bool) {
    let (start, end) = if back { (PI, TAU) } else { (0.0, PI) };
    for (scale, width, a) in [(2.0, 0.28, 0.5), (2.45, 0.16, 0.32)] {
        ctx.set_stroke_style_str(&rgba(mix(color, WHITE, 0.35), a));
        ctx.set_line_width(r * width);
        ctx.begin_path();
        let _ = ctx.ellipse(x, y, r * scale, r * scale * 0.3, tilt, start, end);
        ctx.stroke();
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tether(ctx: &Ctx, x: f64, y: f64, px: f64, py: f64, pr: f64, color: Rgb, t: f64, n: usize) {
    let (dx, dy) = (px - x, py - y);
    let d = (dx * dx + dy * dy).sqrt().max(0.001);
    let (ex, ey) = (px - dx / d * pr * 0.9, py - dy / d * pr * 0.9);
    let _ = ctx.set_global_composite_operation("lighter");
    ctx.set_stroke_style_str(&rgba(color, 0.25));
    ctx.set_line_width(4.0);
    ctx.begin_path();
    ctx.move_to(x, y);
    ctx.line_to(ex, ey);
    ctx.stroke();
    ctx.set_stroke_style_str(&rgba(mix(color, WHITE, 0.5), 0.85));
    ctx.set_line_width(1.3);
    let dash = js_sys::Array::of2(&JsValue::from_f64(3.0), &JsValue::from_f64(5.0));
    let _ = ctx.set_line_dash(&dash);
    ctx.set_line_dash_offset(-t * 30.0 - n as f64 * 3.0);
    ctx.begin_path();
    ctx.move_to(x, y);
    ctx.line_to(ex, ey);
    ctx.stroke();
    let _ = ctx.set_line_dash(&js_sys::Array::new());
    glow(ctx, ex, ey, 7.0 + 2.0 * (t * 5.0).sin(), color, 0.6);
    let _ = ctx.set_global_composite_operation("source-over");
}

#[allow(clippy::too_many_arguments)]
fn draw_ship(ctx: &Ctx, x: f64, y: f64, heading: f64, size: f64, color: Rgb, working: bool, t: f64) {
    ctx.save();
    let _ = ctx.translate(x, y);
    let _ = ctx.rotate(heading);
    // Engine glow behind.
    let _ = ctx.set_global_composite_operation("lighter");
    let flicker = if working { 0.75 + 0.25 * (t * 23.0).sin() } else { 0.45 };
    glow(ctx, -size * 1.1, 0.0, size * 1.6 * flicker, mix(color, (1.0, 0.8, 0.5), 0.4), 0.7);
    let _ = ctx.set_global_composite_operation("source-over");
    ctx.begin_path();
    ctx.move_to(size * 1.2, 0.0);
    ctx.line_to(-size * 0.8, size * 0.7);
    ctx.line_to(-size * 0.45, 0.0);
    ctx.line_to(-size * 0.8, -size * 0.7);
    ctx.close_path();
    ctx.set_fill_style_str(&rgba(mix(color, WHITE, 0.25), 1.0));
    ctx.fill();
    ctx.set_stroke_style_str(&rgba(WHITE, 0.85));
    ctx.set_line_width(1.0);
    ctx.stroke();
    ctx.restore();
}

/// A flare over a ship that needs the user's OK. Off screen, it waits at the edge pointing the
/// way. Returns where it was drawn.
fn draw_flare(ctx: &Ctx, x: f64, y: f64, t: f64, w: f64, h: f64) -> (f64, f64) {
    let (fx, fy) = (x.clamp(28.0, w - 28.0), (y - 26.0).clamp(28.0, h - 28.0));
    let pulse = 0.5 + 0.5 * (t * 4.0).sin();
    let _ = ctx.set_global_composite_operation("lighter");
    glow(ctx, fx, fy, 30.0 + 10.0 * pulse, FLARE, 0.7);
    ctx.set_stroke_style_str(&rgba(FLARE, 0.6 + 0.3 * pulse));
    ctx.set_line_width(1.6);
    for i in 0..8 {
        let a = i as f64 * TAU / 8.0 + t * 0.6;
        let (r0, r1) = (11.0, 19.0 + 7.0 * pulse);
        ctx.begin_path();
        ctx.move_to(fx + a.cos() * r0, fy + a.sin() * r0);
        ctx.line_to(fx + a.cos() * r1, fy + a.sin() * r1);
        ctx.stroke();
    }
    let _ = ctx.set_global_composite_operation("source-over");
    ctx.set_fill_style_str(&rgba(FLARE, 1.0));
    circle(ctx, fx, fy, 9.0);
    ctx.fill();
    ctx.set_fill_style_str("#1a0f02");
    ctx.set_font(&format!("800 13px {FONT}"));
    ctx.set_text_align("center");
    ctx.set_text_baseline("middle");
    let _ = ctx.fill_text("!", fx, fy + 0.5);
    ctx.set_text_baseline("alphabetic");
    if (fx, fy) != (x, y - 26.0) {
        // Point toward the ship.
        let a = (y - fy).atan2(x - fx);
        ctx.set_fill_style_str(&rgba(FLARE, 0.9));
        ctx.begin_path();
        ctx.move_to(fx + a.cos() * 26.0, fy + a.sin() * 26.0);
        ctx.line_to(fx + (a + 0.35).cos() * 17.0, fy + (a + 0.35).sin() * 17.0);
        ctx.line_to(fx + (a - 0.35).cos() * 17.0, fy + (a - 0.35).sin() * 17.0);
        ctx.fill();
    }
    (fx, fy)
}

fn draw_rocket(ctx: &Ctx, x: f64, y: f64, t: f64, fly: f64) {
    ctx.save();
    let _ = ctx.translate(x, y);
    // Tilted while flying in, upright once it arrives.
    let _ = ctx.rotate(-PI / 2.0 + (1.0 - fly) * -0.9 + (t * 1.3).sin() * 0.05);
    let _ = ctx.set_global_composite_operation("lighter");
    let flame = 0.8 + 0.2 * (t * 25.0).sin();
    glow(ctx, -24.0, 0.0, 18.0 * flame, (1.0, 0.6, 0.25), 0.8);
    glow(ctx, -40.0 - (1.0 - fly) * 30.0, 0.0, 14.0, (0.7, 0.75, 0.95), 0.25 * (1.0 - fly * 0.6));
    let _ = ctx.set_global_composite_operation("source-over");
    // Body.
    ctx.begin_path();
    ctx.move_to(24.0, 0.0);
    let _ = ctx.quadratic_curve_to(12.0, -11.0, -14.0, -9.0);
    ctx.line_to(-14.0, 9.0);
    let _ = ctx.quadratic_curve_to(12.0, 11.0, 24.0, 0.0);
    ctx.set_fill_style_str("#f4f6ff");
    ctx.fill();
    // Fins.
    ctx.set_fill_style_str("#2de2c0");
    ctx.begin_path();
    ctx.move_to(-8.0, -9.0);
    ctx.line_to(-19.0, -17.0);
    ctx.line_to(-14.0, -5.0);
    ctx.fill();
    ctx.begin_path();
    ctx.move_to(-8.0, 9.0);
    ctx.line_to(-19.0, 17.0);
    ctx.line_to(-14.0, 5.0);
    ctx.fill();
    ctx.restore();
    // The question mark badge, kept upright.
    ctx.set_fill_style_str("#8b5cf6");
    circle(ctx, x + 15.0, y - 15.0, 11.0);
    ctx.fill();
    ctx.set_stroke_style_str("rgba(255,255,255,0.9)");
    ctx.set_line_width(1.5);
    ctx.stroke();
    ctx.set_fill_style_str("#fff");
    ctx.set_font(&format!("800 13px {FONT}"));
    ctx.set_text_align("center");
    ctx.set_text_baseline("middle");
    let _ = ctx.fill_text("?", x + 15.0, y - 14.5);
    ctx.set_text_baseline("alphabetic");
}

fn round_rect(ctx: &Ctx, x: f64, y: f64, w: f64, h: f64, r: f64) {
    ctx.begin_path();
    ctx.move_to(x + r, y);
    let _ = ctx.arc_to(x + w, y, x + w, y + h, r);
    let _ = ctx.arc_to(x + w, y + h, x, y + h, r);
    let _ = ctx.arc_to(x, y + h, x, y, r);
    let _ = ctx.arc_to(x, y, x + w, y, r);
    ctx.close_path();
}

fn draw_tip(ctx: &Ctx, mx: f64, my: f64, lines: &[(String, bool)], w: f64, h: f64) {
    let pad = 12.0;
    let mut width: f64 = 0.0;
    for (text, bold) in lines {
        ctx.set_font(&if *bold { format!("600 14px {FONT}") } else { format!("400 12.5px {FONT}") });
        width = width.max(ctx.measure_text(text).map(|m| m.width()).unwrap_or(100.0));
    }
    let width = width.min(320.0) + pad * 2.0;
    let height = pad * 2.0 + lines.iter().map(|(_, b)| if *b { 20.0 } else { 18.0 }).sum::<f64>() - 2.0;
    let mut x = mx + 16.0;
    let mut y = my + 16.0;
    if x + width > w - 8.0 {
        x = mx - width - 16.0;
    }
    if y + height > h - 8.0 {
        y = my - height - 16.0;
    }
    round_rect(ctx, x, y, width, height, 12.0);
    ctx.set_fill_style_str("rgba(16, 20, 40, 0.92)");
    ctx.fill();
    ctx.set_stroke_style_str("rgba(139, 92, 246, 0.45)");
    ctx.set_line_width(1.0);
    ctx.stroke();
    ctx.set_text_align("left");
    let mut ty = y + pad + 13.0;
    for (text, bold) in lines {
        if *bold {
            ctx.set_font(&format!("600 14px {FONT}"));
            ctx.set_fill_style_str("#eef2ff");
        } else {
            ctx.set_font(&format!("400 12.5px {FONT}"));
            ctx.set_fill_style_str("#a9b3d6");
        }
        let _ = ctx.fill_text_with_max_width(text, x + pad, ty, width - pad * 2.0);
        ty += if *bold { 20.0 } else { 18.0 };
    }
}
