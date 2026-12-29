//! Where we are looking, and how we get from one view to the next.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Wall position at the middle of the window.
    pub x: f64,
    pub y: f64,
    /// Pixels per wall unit. One photo's cell is one unit wide.
    pub scale: f64,
}

#[derive(Clone, Debug)]
enum Motion {
    Still,
    Fly {
        path: Flight,
        t: f64,
    },
    /// Keeps the wall point under the pointer in place while zooming.
    Zoom {
        to: f64,
        screen: (f64, f64),
        wall: (f64, f64),
    },
    Glide {
        vx: f64,
        vy: f64,
    },
}

pub struct Camera {
    pub view: View,
    pub window: (f64, f64),
    pub limits: (f64, f64),
    motion: Motion,
}

impl Camera {
    pub fn new() -> Self {
        Self { view: View { x: 0.5, y: 0.5, scale: 100.0 }, window: (1280.0, 800.0), limits: (0.01, 1e6), motion: Motion::Still }
    }

    pub fn moving(&self) -> bool {
        !matches!(self.motion, Motion::Still)
    }

    pub fn flying(&self) -> bool {
        matches!(self.motion, Motion::Fly { .. })
    }

    pub fn to_wall(&self, sx: f64, sy: f64) -> (f64, f64) {
        (self.view.x + (sx - self.window.0 / 2.0) / self.view.scale, self.view.y + (sy - self.window.1 / 2.0) / self.view.scale)
    }

    pub fn to_screen(&self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.view.x) * self.view.scale + self.window.0 / 2.0, (y - self.view.y) * self.view.scale + self.window.1 / 2.0)
    }

    /// The view that shows this rectangle whole, inside `pad` pixels
    /// (left/right, top, bottom).
    pub fn fit(&self, x: f64, y: f64, w: f64, h: f64, pad: (f64, f64, f64)) -> View {
        let (aw, ah) = ((self.window.0 - pad.0 * 2.0).max(50.0), (self.window.1 - pad.1 - pad.2).max(50.0));
        let scale = (aw / w).min(ah / h);
        View { x: x + w / 2.0, y: y + h / 2.0 + (pad.2 - pad.1) / 2.0 / scale, scale }
    }

    pub fn jump(&mut self, v: View) {
        self.view = v;
        self.motion = Motion::Still;
    }

    pub fn fly(&mut self, to: View) {
        self.motion = Motion::Fly { path: Flight::new(self.view, to, self.window.0), t: 0.0 };
    }

    /// Where a flight or zoom in progress will end.
    pub fn target_scale(&self) -> f64 {
        match &self.motion {
            Motion::Fly { path, .. } => path.to.scale,
            Motion::Zoom { to, .. } => *to,
            _ => self.view.scale,
        }
    }

    pub fn zoom_at(&mut self, factor: f64, sx: f64, sy: f64) {
        let from = if let Motion::Zoom { to, .. } = self.motion { to } else { self.view.scale };
        let to = (from * factor).clamp(self.limits.0, self.limits.1);
        self.motion = Motion::Zoom { to, screen: (sx, sy), wall: self.to_wall(sx, sy) };
    }

    pub fn drag(&mut self, dx: f64, dy: f64) {
        self.motion = Motion::Still;
        self.view.x -= dx / self.view.scale;
        self.view.y -= dy / self.view.scale;
    }

    /// Lets go of a drag at this speed, in pixels per second.
    pub fn throw(&mut self, vx: f64, vy: f64) {
        if vx.hypot(vy) > 60.0 {
            self.motion = Motion::Glide { vx, vy };
        }
    }

    pub fn step(&mut self, dt: f64) {
        match &mut self.motion {
            Motion::Still => {}
            Motion::Fly { path, t } => {
                *t += dt / path.seconds;
                if *t >= 1.0 {
                    self.view = path.to;
                    self.motion = Motion::Still;
                } else {
                    self.view = path.at(ease(*t));
                }
            }
            Motion::Zoom { to, screen, wall } => {
                let (to, screen, wall) = (*to, *screen, *wall);
                let left = (to / self.view.scale).ln();
                let done = left.abs() < 0.002;
                self.view.scale = if done { to } else { self.view.scale * (left * (1.0 - (-dt * 14.0).exp())).exp() };
                self.view.x = wall.0 - (screen.0 - self.window.0 / 2.0) / self.view.scale;
                self.view.y = wall.1 - (screen.1 - self.window.1 / 2.0) / self.view.scale;
                if done {
                    self.motion = Motion::Still;
                }
            }
            Motion::Glide { vx, vy } => {
                self.view.x -= *vx * dt / self.view.scale;
                self.view.y -= *vy * dt / self.view.scale;
                let k = (-dt * 4.5).exp();
                (*vx, *vy) = (*vx * k, *vy * k);
                if vx.hypot(*vy) < 8.0 {
                    self.motion = Motion::Still;
                }
            }
        }
    }

    /// Stops the wall from leaving the window altogether.
    pub fn keep_near(&mut self, w: f64, h: f64) {
        if !self.flying() {
            self.view.x = self.view.x.clamp(0.0, w.max(0.0));
            self.view.y = self.view.y.clamp(0.0, h.max(0.0));
        }
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

pub fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

/// Van Wijk and Nuij's "smooth and efficient zooming and panning": rises,
/// travels and lands along the path that feels like constant speed.
#[derive(Clone, Debug)]
struct Flight {
    from: View,
    to: View,
    window: f64,
    r0: f64,
    len: f64,
    seconds: f64,
}

const RHO: f64 = 1.35;

impl Flight {
    fn new(from: View, to: View, window: f64) -> Self {
        let (w0, w1) = (window / from.scale, window / to.scale);
        let d = (to.x - from.x).hypot(to.y - from.y);
        let rho2 = RHO * RHO;
        let (r0, len) = if d < w0.min(w1) * 1e-4 {
            (0.0, (w1 / w0).ln().abs() / RHO)
        } else {
            let b0 = (w1 * w1 - w0 * w0 + rho2 * rho2 * d * d) / (2.0 * w0 * rho2 * d);
            let b1 = (w1 * w1 - w0 * w0 - rho2 * rho2 * d * d) / (2.0 * w1 * rho2 * d);
            // asinh form: stays exact where ln(sqrt(b²+1) - b) loses digits.
            let (r0, r1) = (-b0.asinh(), -b1.asinh());
            (r0, (r1 - r0) / RHO)
        };
        Self { from, to, window, r0, len, seconds: (0.35 + len * 0.22).min(2.6) }
    }

    fn at(&self, t: f64) -> View {
        let s = t * self.len;
        let w0 = self.window / self.from.scale;
        let (dx, dy) = (self.to.x - self.from.x, self.to.y - self.from.y);
        let d = dx.hypot(dy);
        if self.r0 == 0.0 {
            let k = (self.to.scale / self.from.scale).ln();
            return View { x: self.from.x + dx * t, y: self.from.y + dy * t, scale: self.from.scale * (k * t).exp() };
        }
        let c = self.r0.cosh();
        let u = w0 / (RHO * RHO * d) * (c * (RHO * s + self.r0).tanh() - self.r0.sinh());
        let w = w0 * c / (RHO * s + self.r0).cosh();
        View { x: self.from.x + dx * u, y: self.from.y + dy * u, scale: self.window / w }
    }
}
