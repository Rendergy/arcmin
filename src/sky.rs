//! The Aurora sky behind every screen: slow ribbons of teal, green and violet light, and a field
//! of softly twinkling stars.

use leptos::prelude::*;

/// A tiny fixed-seed random generator, so the stars are in the same places every launch.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f64) / ((1u64 << 31) as f64)
    }
}

#[component]
pub fn Sky() -> impl IntoView {
    let mut rng = Lcg(0xA2C_31A);
    let stars: Vec<String> = (0..140)
        .map(|_| {
            let x = rng.next() * 100.0;
            let y = rng.next() * 100.0;
            let size = 1.0 + rng.next() * 1.8;
            let delay = rng.next() * 8.0;
            let length = 4.0 + rng.next() * 6.0;
            let glow = 0.35 + rng.next() * 0.65;
            format!(
                "left:{x:.2}%;top:{y:.2}%;width:{size:.1}px;height:{size:.1}px;\
                 animation-delay:-{delay:.1}s;animation-duration:{length:.1}s;--glow:{glow:.2}"
            )
        })
        .collect();

    view! {
        <div class="sky" aria-hidden="true">
            <div class="aurora a1"></div>
            <div class="aurora a2"></div>
            <div class="aurora a3"></div>
            <div class="aurora a4"></div>
            <div class="stars">
                {stars.into_iter().map(|style| view! { <span class="star" style=style></span> }).collect_view()}
            </div>
            <div class="vignette"></div>
        </div>
    }
}
