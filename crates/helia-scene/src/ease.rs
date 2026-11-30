//! Easing functions (mirrored exactly in `base/scene/scene.ts`).

pub const NAMES: &[&str] = &[
    "linear",
    "smooth",
    "in",
    "out",
    "in-out",
    "in-quad",
    "out-quad",
    "in-out-quad",
    "in-cubic",
    "out-cubic",
    "in-out-cubic",
    "in-sine",
    "out-sine",
    "in-out-sine",
    "in-expo",
    "out-expo",
    "in-out-expo",
    "out-back",
    "out-elastic",
    "there-and-back",
    "step",
];

pub fn valid(name: &str) -> bool {
    NAMES.contains(&name)
}

/// Apply easing `name` to `t` in [0, 1].
pub fn apply(name: &str, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    use std::f64::consts::PI;
    match name {
        "linear" => t,
        // manim's `smooth`: a sigmoid rescaled to [0, 1]; here the
        // smootherstep polynomial, which is close and cheap.
        "smooth" => t * t * t * (t * (t * 6.0 - 15.0) + 10.0),
        "in" | "in-cubic" => t * t * t,
        "out" | "out-cubic" => 1.0 - (1.0 - t).powi(3),
        "in-out" | "in-out-cubic" => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            }
        }
        "in-quad" => t * t,
        "out-quad" => 1.0 - (1.0 - t) * (1.0 - t),
        "in-out-quad" => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
            }
        }
        "in-sine" => 1.0 - (t * PI / 2.0).cos(),
        "out-sine" => (t * PI / 2.0).sin(),
        "in-out-sine" => -((PI * t).cos() - 1.0) / 2.0,
        "in-expo" => {
            if t == 0.0 {
                0.0
            } else {
                2f64.powf(10.0 * t - 10.0)
            }
        }
        "out-expo" => {
            if t == 1.0 {
                1.0
            } else {
                1.0 - 2f64.powf(-10.0 * t)
            }
        }
        "in-out-expo" => {
            if t == 0.0 || t == 1.0 {
                t
            } else if t < 0.5 {
                2f64.powf(20.0 * t - 10.0) / 2.0
            } else {
                (2.0 - 2f64.powf(-20.0 * t + 10.0)) / 2.0
            }
        }
        "out-back" => {
            let c1 = 1.70158;
            let c3 = c1 + 1.0;
            1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
        }
        "out-elastic" => {
            if t == 0.0 || t == 1.0 {
                t
            } else {
                let c4 = 2.0 * PI / 3.0;
                2f64.powf(-10.0 * t) * ((t * 10.0 - 0.75) * c4).sin() + 1.0
            }
        }
        // 0 -> 1 -> 0, smooth at both ends (manim's there_and_back).
        "there-and-back" => {
            let u = if t < 0.5 { 2.0 * t } else { 2.0 - 2.0 * t };
            u * u * u * (u * (u * 6.0 - 15.0) + 10.0)
        }
        "step" => {
            if t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        _ => t,
    }
}

/// Does the easing return to its start value at t = 1?
pub fn returns(name: &str) -> bool {
    name == "there-and-back"
}
