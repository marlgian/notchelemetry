use crate::config::DockEdge;
use eframe::egui::{Pos2, Rect, Vec2};
use std::f32::consts::{FRAC_PI_2, PI};

/// Fixed physics substep (240 Hz) for frame-rate independent, rock-solid spring integration.
pub const FIXED_DT: f32 = 1.0 / 240.0;
pub const MAX_FRAME_DT: f32 = 0.050;
pub const SETTLE_POS_EPS: f32 = 0.05;
pub const SETTLE_VEL_EPS: f32 = 0.05;

/// Magnetic edge docking snap radius in logical pixels.
pub const SNAP_RADIUS: f32 = 96.0;

/// Number of perimeter vertices for the soft-body gooey blob.
pub const BLOB_POINTS: usize = 48;

/// 1D damped harmonic oscillator integrated with semi-implicit Euler at fixed 1/240s substeps.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub pos: f32,
    pub vel: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
    acc: f32,
}

impl Spring {
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            pos: initial,
            vel: 0.0,
            target: initial,
            stiffness,
            damping,
            acc: 0.0,
        }
    }

    /// Construct from stiffness `k` and dimensionless damping ratio `zeta`
    /// (`zeta < 1` under-damped / bouncy, `zeta = 1` critically damped).
    pub fn with_ratio(initial: f32, stiffness: f32, damping_ratio: f32) -> Self {
        let damping = 2.0 * damping_ratio * stiffness.sqrt();
        Self::new(initial, stiffness, damping)
    }

    pub fn set_params_ratio(&mut self, stiffness: f32, damping_ratio: f32) {
        self.stiffness = stiffness;
        self.damping = 2.0 * damping_ratio * stiffness.sqrt();
    }

    #[allow(dead_code)]
    pub fn snap_to(&mut self, value: f32) {
        self.pos = value;
        self.target = value;
        self.vel = 0.0;
        self.acc = 0.0;
    }

    pub fn impulse(&mut self, dv: f32) {
        self.vel += dv;
    }

    /// Advance spring by `dt` seconds using fixed 1/240s substeps (clamping `dt <= 50ms`).
    pub fn step(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, MAX_FRAME_DT);
        self.acc += dt;
        while self.acc >= FIXED_DT {
            let force = self.stiffness * (self.target - self.pos) - self.damping * self.vel;
            self.vel += force * FIXED_DT;
            self.pos += self.vel * FIXED_DT;
            self.acc -= FIXED_DT;
        }
    }

    pub fn is_settled(&self) -> bool {
        (self.pos - self.target).abs() < SETTLE_POS_EPS && self.vel.abs() < SETTLE_VEL_EPS
    }

    /// Snap cleanly once within settling tolerance so micro-oscillations stop and CPU sleeps.
    pub fn settle_if_close(&mut self) -> bool {
        if self.is_settled() {
            self.pos = self.target;
            self.vel = 0.0;
            self.acc = 0.0;
            true
        } else {
            false
        }
    }
}

/// 2D coupled pair of springs for position or offset tracking.
#[derive(Clone, Copy, Debug)]
pub struct Spring2D {
    pub x: Spring,
    pub y: Spring,
}

impl Spring2D {
    pub fn with_ratio(initial: Pos2, stiffness: f32, damping_ratio: f32) -> Self {
        Self {
            x: Spring::with_ratio(initial.x, stiffness, damping_ratio),
            y: Spring::with_ratio(initial.y, stiffness, damping_ratio),
        }
    }

    pub fn set_target(&mut self, target: Pos2) {
        self.x.target = target.x;
        self.y.target = target.y;
    }

    #[allow(dead_code)]
    pub fn snap_to(&mut self, pos: Pos2) {
        self.x.snap_to(pos.x);
        self.y.snap_to(pos.y);
    }

    pub fn set_params_ratio(&mut self, stiffness: f32, damping_ratio: f32) {
        self.x.set_params_ratio(stiffness, damping_ratio);
        self.y.set_params_ratio(stiffness, damping_ratio);
    }

    pub fn step(&mut self, dt: f32) {
        self.x.step(dt);
        self.y.step(dt);
    }

    pub fn pos(&self) -> Pos2 {
        Pos2::new(self.x.pos, self.y.pos)
    }

    pub fn vel(&self) -> Vec2 {
        Vec2::new(self.x.vel, self.y.vel)
    }

    pub fn is_settled(&self) -> bool {
        self.x.is_settled() && self.y.is_settled()
    }

    pub fn settle_if_close(&mut self) -> bool {
        let sx = self.x.settle_if_close();
        let sy = self.y.settle_if_close();
        sx && sy
    }
}

/// Expanding accent ripple ring triggered on click release or magnetic dock landing.
#[derive(Clone, Copy, Debug)]
pub struct Ripple {
    pub center: Pos2,
    pub radius: f32,
    pub max_radius: f32,
    pub age: f32,
    pub duration: f32,
}

impl Ripple {
    pub fn new(center: Pos2, start_radius: f32, max_radius: f32, duration: f32) -> Self {
        Self {
            center,
            radius: start_radius,
            max_radius,
            age: 0.0,
            duration: duration.max(0.05),
        }
    }

    pub fn step(&mut self, dt: f32) -> bool {
        self.age += dt.clamp(0.0, MAX_FRAME_DT);
        let u = (self.age / self.duration).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - u) * (1.0 - u);
        self.radius = self.radius.max(self.max_radius * ease);
        self.age < self.duration
    }

    pub fn alpha(&self) -> f32 {
        let u = (self.age / self.duration).clamp(0.0, 1.0);
        (1.0 - u) * (1.0 - u) * 0.45
    }
}

/// Soft-body gooey perimeter blob: 48 perimeter points with rest springs and neighbor wave coupling.
#[derive(Clone, Debug)]
pub struct GooeyBlob {
    /// Local displacement offset per perimeter vertex relative to rest rounded-rect.
    pub disp: Vec<Vec2>,
    /// Velocity per perimeter vertex.
    pub vel: Vec<Vec2>,
    /// Accumulated substep time.
    acc: f32,
}

impl GooeyBlob {
    pub fn new() -> Self {
        Self {
            disp: vec![Vec2::ZERO; BLOB_POINTS],
            vel: vec![Vec2::ZERO; BLOB_POINTS],
            acc: 0.0,
        }
    }

    /// Apply a localized soft-body impulse around a world-space point (or directional wave).
    /// `point`: position on/near the blob; `dir_strength`: impulse velocity vector (px/s).
    /// `falloff_radius`: spatial influence radius in px.
    pub fn poke_at(
        &mut self,
        rest_pts: &[Pos2],
        point: Pos2,
        dir_strength: Vec2,
        falloff_radius: f32,
    ) {
        let r2 = (falloff_radius * falloff_radius).max(1.0);
        for (i, &p) in rest_pts.iter().enumerate().take(BLOB_POINTS) {
            let d2 = (p - point).length_sq();
            let w = (-d2 / (2.0 * r2)).exp();
            if w > 0.02 {
                self.vel[i] += dir_strength * w;
            }
        }
    }

    /// Apply a directional jelly poke across the entire blob (e.g. open/close wobble or drag release).
    pub fn poke_dir(&mut self, dir: Vec2, strength: f32) {
        let dir_n = if dir.length_sq() > 1e-6 {
            dir.normalized()
        } else {
            Vec2::new(0.0, 1.0)
        };
        let n = BLOB_POINTS as f32;
        for (i, v) in self.vel.iter_mut().enumerate().take(BLOB_POINTS) {
            let ang = (i as f32 / n) * 2.0 * PI;
            let normal = Vec2::new(ang.cos(), ang.sin());
            // Combine translational push + subtle second-harmonic squish wave
            let align = normal.dot(dir_n);
            let wave = (2.0 * ang).sin() * 0.35;
            *v += dir_n * (strength * (0.55 + 0.45 * align)) + normal * (strength * wave);
        }
    }

    /// Push vertices inward near `point` while slightly bulging perpendicular sides (click squash).
    pub fn dent_at(&mut self, rest_pts: &[Pos2], center: Pos2, point: Pos2, strength: f32) {
        let inward = (center - point).normalized();
        let perp = Vec2::new(-inward.y, inward.x);
        for (i, &p) in rest_pts.iter().enumerate().take(BLOB_POINTS) {
            let d = (p - point).length();
            let w = (-d * d / (2.0 * 52.0 * 52.0)).exp();
            let side = ((p - center).normalized().dot(perp)).signum();
            self.vel[i] += inward * (strength * w) + perp * (side * strength * 0.25 * (1.0 - w));
        }
    }

    /// Step the soft-body perimeter springs + neighbor wave coupling at fixed 1/240s substeps.
    /// `anchor_weights`: 0.0 for edge-pinned bezel vertices, 1.0 for free wobbling vertices.
    pub fn step(&mut self, dt: f32, anchor_weights: &[f32]) {
        let dt = dt.clamp(0.0, MAX_FRAME_DT);
        self.acc += dt;

        let k_rest = 260.0_f32;
        let k_neighbor = 135.0_f32;
        let damping = 15.5_f32;
        let max_disp = 28.0_f32;
        let n = BLOB_POINTS;

        while self.acc >= FIXED_DT {
            let mut acc_buf = [Vec2::ZERO; BLOB_POINTS];
            for i in 0..n {
                let prev = self.disp[(i + n - 1) % n];
                let next = self.disp[(i + 1) % n];
                let cur = self.disp[i];
                let laplacian = (prev + next) * 0.5 - cur;
                acc_buf[i] = -cur * k_rest + laplacian * k_neighbor - self.vel[i] * damping;
            }
            for i in 0..n {
                let w = anchor_weights.get(i).copied().unwrap_or(1.0);
                if w <= 0.001 {
                    self.disp[i] = Vec2::ZERO;
                    self.vel[i] = Vec2::ZERO;
                } else {
                    self.vel[i] += acc_buf[i] * FIXED_DT;
                    self.disp[i] += self.vel[i] * FIXED_DT;
                    let len = self.disp[i].length();
                    let limit = max_disp * w;
                    if len > limit {
                        self.disp[i] *= limit / len;
                        self.vel[i] *= 0.6;
                    }
                }
            }
            self.acc -= FIXED_DT;
        }
    }

    pub fn is_settled(&self) -> bool {
        for i in 0..BLOB_POINTS {
            if self.disp[i].length_sq() > SETTLE_POS_EPS * SETTLE_POS_EPS
                || self.vel[i].length_sq() > SETTLE_VEL_EPS * SETTLE_VEL_EPS
            {
                return false;
            }
        }
        true
    }

    pub fn settle_if_close(&mut self) -> bool {
        if self.is_settled() {
            for i in 0..BLOB_POINTS {
                self.disp[i] = Vec2::ZERO;
                self.vel[i] = Vec2::ZERO;
            }
            self.acc = 0.0;
            true
        } else {
            false
        }
    }

    /// Build final deformed perimeter points combining rest shape, soft-body offsets,
    /// press squash/stretch, and velocity jelly deformation.
    #[allow(clippy::too_many_arguments)]
    pub fn build_deformed_points(
        &self,
        rest_pts: &[Pos2],
        anchor_weights: &[f32],
        center: Pos2,
        scale: Vec2,
        drag_vel: Vec2,
        subdivisions: usize,
    ) -> Vec<Pos2> {
        let speed = drag_vel.length();
        // Area-preserving velocity stretch (up to 1.25x along velocity vector)
        let (vel_dir, stretch, squash, trail_lag) = if speed > 15.0 {
            let dir = drag_vel / speed;
            let s = (1.0 + (speed / 1600.0).min(0.25)).min(1.25);
            let q = 1.0 / s.sqrt().max(0.8);
            let lag = (speed / 110.0).min(12.0);
            (dir, s, q, lag)
        } else {
            (Vec2::X, 1.0, 1.0, 0.0)
        };
        let vel_perp = Vec2::new(-vel_dir.y, vel_dir.x);

        let mut control = Vec::with_capacity(rest_pts.len());
        for (i, &rp) in rest_pts.iter().enumerate() {
            let w = anchor_weights.get(i).copied().unwrap_or(1.0);
            let mut rel = rp - center;

            // Scale around center (attenuated by anchor weight so docked edge stays flush)
            let sx = 1.0 + (scale.x - 1.0) * w;
            let sy = 1.0 + (scale.y - 1.0) * w;
            rel.x *= sx;
            rel.y *= sy;

            // Velocity squash & stretch + trailing-edge jelly lag
            if speed > 15.0 && w > 0.01 {
                let along = rel.dot(vel_dir);
                let across = rel.dot(vel_perp);
                let s_eff = 1.0 + (stretch - 1.0) * w;
                let q_eff = 1.0 + (squash - 1.0) * w;
                let mut deformed = vel_dir * (along * s_eff) + vel_perp * (across * q_eff);
                // Trailing half (along < 0) lags behind slightly for jelly inertia
                if along < 0.0 {
                    let tail = (-along / 60.0).clamp(0.0, 1.0);
                    deformed -= vel_dir * (trail_lag * tail * w);
                }
                rel = deformed;
            }

            let offset = self.disp.get(i).copied().unwrap_or(Vec2::ZERO) * w;
            control.push(center + rel + offset);
        }

        if subdivisions <= 1 {
            return control;
        }
        catmull_rom_closed(&control, subdivisions)
    }
}

/// Generate a fixed `BLOB_POINTS` (48) corner-weighted perimeter around a rounded rectangle,
/// concentrating samples along rounded corner arcs so pill corners are properly round,
/// while placing exact vertices on sharp 90° docked bezel corners.
/// Also returns per-vertex anchor weights (`0.0` on docked bezel edge, `1.0` on free sides).
pub fn sample_rounded_rect_perimeter(
    rect: Rect,
    docked_edge: Option<DockEdge>,
    r: f32,
) -> (Vec<Pos2>, Vec<f32>) {
    let w = rect.width().max(2.0);
    let h = rect.height().max(2.0);
    let r = r.min(w * 0.49).min(h * 0.49).max(0.0);

    let (r_nw, r_ne, r_se, r_sw) = match docked_edge {
        Some(DockEdge::Top) => (0.0, 0.0, r, r),
        Some(DockEdge::Bottom) => (r, r, 0.0, 0.0),
        Some(DockEdge::Left) => (0.0, r, r, 0.0),
        Some(DockEdge::Right) => (r, 0.0, 0.0, r),
        None => (r, r, r, r),
    };

    let corners: [(Pos2, f32, f32, f32); 4] = [
        (
            Pos2::new(rect.left() + r_nw, rect.top() + r_nw),
            r_nw,
            PI,
            PI + FRAC_PI_2,
        ),
        (
            Pos2::new(rect.right() - r_ne, rect.top() + r_ne),
            r_ne,
            -FRAC_PI_2,
            0.0,
        ),
        (
            Pos2::new(rect.right() - r_se, rect.bottom() - r_se),
            r_se,
            0.0,
            FRAC_PI_2,
        ),
        (
            Pos2::new(rect.left() + r_sw, rect.bottom() - r_sw),
            r_sw,
            FRAC_PI_2,
            PI,
        ),
    ];

    // Corner-weighted point budget summing to exactly BLOB_POINTS (48):
    // - Rounded corners get generous arc samples (8 pts each for 4 rounded corners; 10 pts each for 2 rounded corners)
    // - Sharp docked bezel corners get 1 exact corner vertex
    // - Remaining points are distributed proportionally across the 4 straight edges (interior samples)
    let rounded_count = corners.iter().filter(|c| c.1 > 0.5).count();
    let arc_pts_each: usize = match rounded_count {
        4 => 8,  // 32 corner pts + 16 edge interior pts = 48
        2 => 10, // 20 corner pts + 2 sharp corners + 26 edge interior pts = 48
        _ => 8,
    };

    let mut corner_counts = [1usize; 4];
    let mut corner_total = 0usize;
    for (i, &(_, rad, _, _)) in corners.iter().enumerate() {
        let c = if rad > 0.5 { arc_pts_each } else { 1 };
        corner_counts[i] = c;
        corner_total += c;
    }

    let edge_budget = BLOB_POINTS.saturating_sub(corner_total);
    let edge_lens = [
        (w - r_nw - r_ne).max(0.0), // Top
        (h - r_ne - r_se).max(0.0), // Right
        (w - r_se - r_sw).max(0.0), // Bottom
        (h - r_sw - r_nw).max(0.0), // Left
    ];
    let len_sum: f32 = edge_lens.iter().sum::<f32>().max(1.0);
    let mut edge_counts = [0usize; 4];
    let mut assigned = 0usize;
    for i in 0..4 {
        let c = ((edge_lens[i] / len_sum) * edge_budget as f32).floor() as usize;
        edge_counts[i] = c;
        assigned += c;
    }
    // Distribute any remainder to the longest straight edges
    let mut rem = edge_budget.saturating_sub(assigned);
    let mut order = [0usize, 1, 2, 3];
    order.sort_by(|&a, &b| {
        edge_lens[b]
            .partial_cmp(&edge_lens[a])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut oi = 0usize;
    while rem > 0 {
        edge_counts[order[oi % 4]] += 1;
        rem -= 1;
        oi += 1;
    }

    let corner_point = |c: (Pos2, f32, f32, f32), t: f32| -> Pos2 {
        if c.1 <= 0.5 {
            c.0
        } else {
            let a = c.2 + (c.3 - c.2) * t;
            Pos2::new(c.0.x + c.1 * a.cos(), c.0.y + c.1 * a.sin())
        }
    };

    let mut pts = Vec::with_capacity(BLOB_POINTS);
    let mut weights = Vec::with_capacity(BLOB_POINTS);

    let push_pt = |pts: &mut Vec<Pos2>, weights: &mut Vec<f32>, p: Pos2| {
        let weight = match docked_edge {
            Some(DockEdge::Top) => ((p.y - rect.top()) / 10.0).clamp(0.0, 1.0),
            Some(DockEdge::Bottom) => ((rect.bottom() - p.y) / 10.0).clamp(0.0, 1.0),
            Some(DockEdge::Left) => ((p.x - rect.left()) / 10.0).clamp(0.0, 1.0),
            Some(DockEdge::Right) => ((rect.right() - p.x) / 10.0).clamp(0.0, 1.0),
            None => 1.0,
        };
        pts.push(p);
        weights.push(weight);
    };

    for i in 0..4 {
        let c = corners[i];
        let cc = corner_counts[i];
        if cc <= 1 {
            push_pt(&mut pts, &mut weights, corner_point(c, 0.0));
        } else {
            for s in 0..cc {
                let t = s as f32 / (cc - 1) as f32;
                push_pt(&mut pts, &mut weights, corner_point(c, t));
            }
        }
        // Straight edge interior points between end of corner i and start of corner (i+1)%4
        let ec = edge_counts[i];
        if ec > 0 {
            let start = corner_point(c, 1.0);
            let end = corner_point(corners[(i + 1) % 4], 0.0);
            for s in 1..=ec {
                let t = s as f32 / (ec + 1) as f32;
                let p = Pos2::new(
                    start.x + (end.x - start.x) * t,
                    start.y + (end.y - start.y) * t,
                );
                push_pt(&mut pts, &mut weights, p);
            }
        }
    }

    debug_assert_eq!(pts.len(), BLOB_POINTS);
    (pts, weights)
}

/// Smooth closed Catmull-Rom spline loop through `pts`.
pub fn catmull_rom_closed(pts: &[Pos2], subdivisions: usize) -> Vec<Pos2> {
    let n = pts.len();
    if n < 3 || subdivisions <= 1 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(n * subdivisions);
    for i in 0..n {
        let p0 = pts[(i + n - 1) % n];
        let p1 = pts[i];
        let p2 = pts[(i + 1) % n];
        let p3 = pts[(i + 2) % n];
        for s in 0..subdivisions {
            let t = s as f32 / subdivisions as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.x)
                    + (-p0.x + p2.x) * t
                    + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                    + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5
                * ((2.0 * p1.y)
                    + (-p0.y + p2.y) * t
                    + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                    + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            out.push(Pos2::new(x, y));
        }
    }
    out
}

/// Build a metaball-style concave bezier "gooey neck" polygon bridging the blob to a nearby screen edge.
/// Returns `None` if the blob is flush or too far (> `max_gap`) from the edge.
pub fn build_gooey_neck_polygon(
    blob_rect: Rect,
    edge: DockEdge,
    work: Rect,
    max_gap: f32,
) -> Option<Vec<Pos2>> {
    let gap = match edge {
        DockEdge::Top => blob_rect.top() - work.top(),
        DockEdge::Bottom => work.bottom() - blob_rect.bottom(),
        DockEdge::Left => blob_rect.left() - work.left(),
        DockEdge::Right => work.right() - blob_rect.right(),
    };

    if gap <= 1.5 || gap >= max_gap {
        return None;
    }

    let t = (gap / max_gap).clamp(0.0, 1.0);
    // Neck thins gracefully as it stretches before snapping
    let pinch = 1.0 - t * 0.72;
    let segs = 10;

    let sample_cubic = |p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2, s: f32| -> Pos2 {
        let inv = 1.0 - s;
        Pos2::new(
            inv * inv * inv * p0.x
                + 3.0 * inv * inv * s * p1.x
                + 3.0 * inv * s * s * p2.x
                + s * s * s * p3.x,
            inv * inv * inv * p0.y
                + 3.0 * inv * inv * s * p1.y
                + 3.0 * inv * s * s * p2.y
                + s * s * s * p3.y,
        )
    };

    let (e_a, b_a, b_b, e_b, inward_a, inward_b) = match edge {
        DockEdge::Top => {
            let cx = blob_rect.center().x;
            let half_base = (blob_rect.width() * 0.34 * pinch).max(10.0);
            let half_blob = (blob_rect.width() * 0.26 * pinch).max(8.0);
            let y_edge = work.top();
            let y_blob = blob_rect.top() + 8.0;
            let waist_y = (y_edge + y_blob) * 0.5;
            let waist_half = half_blob * (0.45 + 0.35 * (1.0 - t));
            (
                Pos2::new(cx - half_base, y_edge),
                Pos2::new(cx - half_blob, y_blob),
                Pos2::new(cx + half_blob, y_blob),
                Pos2::new(cx + half_base, y_edge),
                Pos2::new(cx - waist_half, waist_y),
                Pos2::new(cx + waist_half, waist_y),
            )
        }
        DockEdge::Bottom => {
            let cx = blob_rect.center().x;
            let half_base = (blob_rect.width() * 0.34 * pinch).max(10.0);
            let half_blob = (blob_rect.width() * 0.26 * pinch).max(8.0);
            let y_edge = work.bottom();
            let y_blob = blob_rect.bottom() - 8.0;
            let waist_y = (y_edge + y_blob) * 0.5;
            let waist_half = half_blob * (0.45 + 0.35 * (1.0 - t));
            (
                Pos2::new(cx - half_base, y_edge),
                Pos2::new(cx - half_blob, y_blob),
                Pos2::new(cx + half_blob, y_blob),
                Pos2::new(cx + half_base, y_edge),
                Pos2::new(cx - waist_half, waist_y),
                Pos2::new(cx + waist_half, waist_y),
            )
        }
        DockEdge::Left => {
            let cy = blob_rect.center().y;
            let half_base = (blob_rect.height() * 0.34 * pinch).max(10.0);
            let half_blob = (blob_rect.height() * 0.26 * pinch).max(8.0);
            let x_edge = work.left();
            let x_blob = blob_rect.left() + 8.0;
            let waist_x = (x_edge + x_blob) * 0.5;
            let waist_half = half_blob * (0.45 + 0.35 * (1.0 - t));
            (
                Pos2::new(x_edge, cy - half_base),
                Pos2::new(x_blob, cy - half_blob),
                Pos2::new(x_blob, cy + half_blob),
                Pos2::new(x_edge, cy + half_base),
                Pos2::new(waist_x, cy - waist_half),
                Pos2::new(waist_x, cy + waist_half),
            )
        }
        DockEdge::Right => {
            let cy = blob_rect.center().y;
            let half_base = (blob_rect.height() * 0.34 * pinch).max(10.0);
            let half_blob = (blob_rect.height() * 0.26 * pinch).max(8.0);
            let x_edge = work.right();
            let x_blob = blob_rect.right() - 8.0;
            let waist_x = (x_edge + x_blob) * 0.5;
            let waist_half = half_blob * (0.45 + 0.35 * (1.0 - t));
            (
                Pos2::new(x_edge, cy - half_base),
                Pos2::new(x_blob, cy - half_blob),
                Pos2::new(x_blob, cy + half_blob),
                Pos2::new(x_edge, cy + half_base),
                Pos2::new(waist_x, cy - waist_half),
                Pos2::new(waist_x, cy + waist_half),
            )
        }
    };

    let mut poly = Vec::with_capacity(segs * 2 + 4);
    for i in 0..=segs {
        let s = i as f32 / segs as f32;
        poly.push(sample_cubic(e_a, inward_a, inward_a, b_a, s));
    }
    for i in 0..=segs {
        let s = i as f32 / segs as f32;
        poly.push(sample_cubic(b_b, inward_b, inward_b, e_b, s));
    }
    Some(poly)
}

/// Center snap detent threshold (~4% of edge span)
pub const CENTER_SNAP_THRESHOLD: f32 = 0.04;

/// Minimum pixels of the blob that must remain visible inside the work area during off-screen drags
pub const MIN_VISIBLE_PX: f32 = 24.0;

/// Exact crisp rounded-rect polygon (zero Catmull-Rom corner overshoot / zero corner sliver).
/// Used whenever the soft-body blob is settled, and for exact bezel-edge rendering on all 4 edges.
pub fn build_exact_rounded_rect(rect: Rect, docked_edge: Option<DockEdge>, r: f32) -> Vec<Pos2> {
    let w = rect.width().max(2.0);
    let h = rect.height().max(2.0);
    let r = r.min(w * 0.49).min(h * 0.49).max(0.0);

    let (r_nw, r_ne, r_se, r_sw) = match docked_edge {
        Some(DockEdge::Top) => (0.0, 0.0, r, r),
        Some(DockEdge::Bottom) => (r, r, 0.0, 0.0),
        Some(DockEdge::Left) => (0.0, r, r, 0.0),
        Some(DockEdge::Right) => (r, 0.0, 0.0, r),
        None => (r, r, r, r),
    };

    let mut pts = Vec::with_capacity(56);
    let add_arc = |pts: &mut Vec<Pos2>, c: Pos2, rad: f32, a0: f32, a1: f32| {
        if rad <= 0.5 {
            pts.push(c);
            return;
        }
        let segs = 12;
        for i in 0..=segs {
            let t = i as f32 / segs as f32;
            let a = a0 + (a1 - a0) * t;
            pts.push(Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin()));
        }
    };

    add_arc(
        &mut pts,
        Pos2::new(rect.left() + r_nw, rect.top() + r_nw),
        r_nw,
        PI,
        PI + FRAC_PI_2,
    );
    add_arc(
        &mut pts,
        Pos2::new(rect.right() - r_ne, rect.top() + r_ne),
        r_ne,
        -FRAC_PI_2,
        0.0,
    );
    add_arc(
        &mut pts,
        Pos2::new(rect.right() - r_se, rect.bottom() - r_se),
        r_se,
        0.0,
        FRAC_PI_2,
    );
    add_arc(
        &mut pts,
        Pos2::new(rect.left() + r_sw, rect.bottom() - r_sw),
        r_sw,
        FRAC_PI_2,
        PI,
    );
    pts
}

/// Clamp a blob center so at least `MIN_VISIBLE_PX` of the blob stays inside `work`.
pub fn clamp_blob_in_work_area(center: Pos2, size: Vec2, work: Rect) -> Pos2 {
    let min_x = work.left() - size.x * 0.5 + MIN_VISIBLE_PX;
    let max_x = work.right() + size.x * 0.5 - MIN_VISIBLE_PX;
    let min_y = work.top() - size.y * 0.5 + MIN_VISIBLE_PX;
    let max_y = work.bottom() + size.y * 0.5 - MIN_VISIBLE_PX;
    Pos2::new(
        center.x.clamp(min_x.min(max_x), max_x.max(min_x)),
        center.y.clamp(min_y.min(max_y), max_y.max(min_y)),
    )
}

/// Magnetic edge snap zone result while dragging.
#[derive(Clone, Copy, Debug)]
pub struct MagneticSnap {
    pub edge: DockEdge,
    pub ratio: f32,
    pub snapped_center: bool,
    pub distance: f32,
    /// 0.0 at SNAP_RADIUS, 1.0 flush at the edge.
    pub strength: f32,
    pub ghost_rect: Rect,
}

/// Compute the docked rect for a pill/panel of `size` on `edge` at `ratio` within `work`.
pub fn docked_slot_rect(work: Rect, edge: DockEdge, ratio: f32, size: Vec2) -> Rect {
    let r = ratio.clamp(0.0, 1.0);
    match edge {
        DockEdge::Top => {
            let max_x = (work.right() - size.x).max(work.left());
            let x = work.left() + r * (max_x - work.left());
            Rect::from_min_size(Pos2::new(x, work.top()), size)
        }
        DockEdge::Bottom => {
            let max_x = (work.right() - size.x).max(work.left());
            let x = work.left() + r * (max_x - work.left());
            Rect::from_min_size(Pos2::new(x, work.bottom() - size.y), size)
        }
        DockEdge::Left => {
            let max_y = (work.bottom() - size.y).max(work.top());
            let y = work.top() + r * (max_y - work.top());
            Rect::from_min_size(Pos2::new(work.left(), y), size)
        }
        DockEdge::Right => {
            let max_y = (work.bottom() - size.y).max(work.top());
            let y = work.top() + r * (max_y - work.top());
            Rect::from_min_size(Pos2::new(work.right() - size.x, y), size)
        }
    }
}

/// Determine nearest edge & ratio for a given center point (always returns an edge).
/// In corner overlaps, nearest edge wins; exact ties prefer side edges (Left/Right).
/// Returns `(edge, ratio, snapped_center, distance, ghost_rect)`.
pub fn nearest_edge_slot(
    center: Pos2,
    work: Rect,
    horiz_pill: Vec2,
    vert_pill: Vec2,
) -> (DockEdge, f32, bool, f32, Rect) {
    let d_top = (center.y - work.top()).max(0.0);
    let d_bottom = (work.bottom() - center.y).max(0.0);
    let d_left = (center.x - work.left()).max(0.0);
    let d_right = (work.right() - center.x).max(0.0);

    // Side edges checked first so exact corner ties prefer Left/Right
    let mut best_edge = DockEdge::Left;
    let mut best_dist = d_left;
    if d_right < best_dist {
        best_edge = DockEdge::Right;
        best_dist = d_right;
    }
    if d_top < best_dist - 0.001 {
        best_edge = DockEdge::Top;
        best_dist = d_top;
    }
    if d_bottom < best_dist - 0.001 {
        best_edge = DockEdge::Bottom;
        best_dist = d_bottom;
    }

    let pill_sz = match best_edge {
        DockEdge::Top | DockEdge::Bottom => horiz_pill,
        DockEdge::Left | DockEdge::Right => vert_pill,
    };

    let mut ratio = match best_edge {
        DockEdge::Top | DockEdge::Bottom => {
            let span = (work.width() - pill_sz.x).max(1.0);
            ((center.x - work.left() - pill_sz.x * 0.5) / span).clamp(0.0, 1.0)
        }
        DockEdge::Left | DockEdge::Right => {
            let span = (work.height() - pill_sz.y).max(1.0);
            ((center.y - work.top() - pill_sz.y * 0.5) / span).clamp(0.0, 1.0)
        }
    };

    let snapped_center = (ratio - 0.5).abs() <= CENTER_SNAP_THRESHOLD;
    if snapped_center {
        ratio = 0.5;
    }

    let ghost_rect = docked_slot_rect(work, best_edge, ratio, pill_sz);
    (best_edge, ratio, snapped_center, best_dist, ghost_rect)
}

/// Check if `center` is inside any edge's magnetic snap zone (`SNAP_RADIUS`).
pub fn compute_magnetic_snap(
    center: Pos2,
    work: Rect,
    horiz_pill: Vec2,
    vert_pill: Vec2,
) -> Option<MagneticSnap> {
    let (edge, ratio, snapped_center, distance, ghost_rect) =
        nearest_edge_slot(center, work, horiz_pill, vert_pill);
    if distance <= SNAP_RADIUS {
        let strength = (1.0 - distance / SNAP_RADIUS).clamp(0.0, 1.0);
        Some(MagneticSnap {
            edge,
            ratio,
            snapped_center,
            distance,
            strength,
            ghost_rect,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_fixed_substep_frame_rate_independent() {
        // Running 0.50s at 30Hz, 60Hz, and 120Hz executes identical 120 fixed 1/240s substeps
        let run = |hz: usize| {
            let mut s = Spring::with_ratio(0.0, 260.0, 0.52);
            s.target = 100.0;
            let dt = 1.0 / hz as f32;
            let steps = hz / 2; // exact 0.50s for 30, 60, and 120 Hz
            for _ in 0..steps {
                s.step(dt);
            }
            (s.pos, s.vel)
        };
        let (p30, v30) = run(30);
        let (p60, _v60) = run(60);
        let (p120, v120) = run(120);
        assert!((p30 - p60).abs() < 0.01, "p30={} p60={}", p30, p60);
        assert!((p60 - p120).abs() < 0.01, "p60={} p120={}", p60, p120);
        assert!((v30 - v120).abs() < 0.05, "v30={} v120={}", v30, v120);
    }

    #[test]
    fn spring_underdamped_overshoot_and_settle() {
        let mut s = Spring::with_ratio(0.0, 260.0, 0.52);
        s.target = 100.0;
        let mut max_pos = 0.0_f32;
        let mut settled_step = None;
        for step in 0..600 {
            s.step(1.0 / 60.0);
            max_pos = max_pos.max(s.pos);
            if s.settle_if_close() {
                settled_step = Some(step);
                break;
            }
        }
        // Damping ratio ~0.52 produces ~14-16% overshoot (within 10-20% gooey range)
        assert!(
            (110.0..=122.0).contains(&max_pos),
            "expected 10-22% overshoot, got max_pos={}",
            max_pos
        );
        assert!(settled_step.is_some(), "spring should settle cleanly");
        assert!((s.pos - 100.0).abs() < 0.001);
        assert!(s.vel.abs() < 0.001);
    }

    #[test]
    fn spring_clamps_huge_dt_safely() {
        let mut s = Spring::with_ratio(0.0, 280.0, 0.55);
        s.target = 100.0;
        // Simulate a 5-second stall after idle
        s.step(5.0);
        assert!(s.pos.is_finite());
        assert!(s.vel.is_finite());
        assert!(
            s.pos < 130.0,
            "clamped dt must not explode spring: {}",
            s.pos
        );
    }

    #[test]
    fn gooey_blob_poke_propagates_and_settles() {
        let rect = Rect::from_min_size(Pos2::new(100.0, 0.0), Vec2::new(280.0, 32.0));
        let (rest, weights) = sample_rounded_rect_perimeter(rect, Some(DockEdge::Top), 16.0);
        assert_eq!(rest.len(), BLOB_POINTS);

        // Verify corner-weighted sampling places plenty of smooth vertices on the rounded pill corners
        let se_corner_pts = rest
            .iter()
            .filter(|p| p.x >= rect.right() - 16.1 && p.y >= rect.bottom() - 16.1)
            .count();
        assert!(
            se_corner_pts >= 8,
            "rounded pill corner should have >= 8 vertices, got {}",
            se_corner_pts
        );

        let mut blob = GooeyBlob::new();
        blob.poke_at(&rest, Pos2::new(240.0, 32.0), Vec2::new(0.0, 120.0), 40.0);
        assert!(!blob.is_settled());

        // Step a few frames and confirm docked top edge remains anchored (disp == 0)
        for _ in 0..10 {
            blob.step(1.0 / 60.0, &weights);
        }
        let mut moved_any = false;
        for i in 0..BLOB_POINTS {
            if weights[i] <= 0.001 {
                assert_eq!(blob.disp[i], Vec2::ZERO, "top docked edge must stay flush");
            } else if blob.disp[i].length() > 0.5 {
                moved_any = true;
            }
        }
        assert!(moved_any, "free bottom vertices should wobble after poke");

        // Eventually settles cleanly to zero
        for _ in 0..300 {
            blob.step(1.0 / 60.0, &weights);
            if blob.settle_if_close() {
                break;
            }
        }
        assert!(blob.is_settled());
    }

    #[test]
    fn magnetic_docking_snap_and_corner_tiebreak() {
        let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1040.0));
        let hp = Vec2::new(276.0, 32.0);
        let vp = Vec2::new(56.0, 168.0);

        // Center of screen: outside all snap zones
        assert!(compute_magnetic_snap(Pos2::new(960.0, 520.0), work, hp, vp).is_none());

        // Near top edge
        let top_snap = compute_magnetic_snap(Pos2::new(960.0, 40.0), work, hp, vp).unwrap();
        assert_eq!(top_snap.edge, DockEdge::Top);
        assert!(top_snap.strength > 0.5);

        // Exact top-right corner tie (40px from top, 40px from right): prefers side edge (Right)
        let corner_tie = compute_magnetic_snap(Pos2::new(1880.0, 40.0), work, hp, vp).unwrap();
        assert_eq!(corner_tie.edge, DockEdge::Right);

        // Clearly closer to top in top-right corner (20px from top, 60px from right): Top wins
        let corner_top = compute_magnetic_snap(Pos2::new(1860.0, 20.0), work, hp, vp).unwrap();
        assert_eq!(corner_top.edge, DockEdge::Top);

        // All 4 corner tie-breaks prefer side edges (Left/Right)
        assert_eq!(
            compute_magnetic_snap(Pos2::new(40.0, 40.0), work, hp, vp)
                .unwrap()
                .edge,
            DockEdge::Left
        );
        assert_eq!(
            compute_magnetic_snap(Pos2::new(40.0, 1000.0), work, hp, vp)
                .unwrap()
                .edge,
            DockEdge::Left
        );
        assert_eq!(
            compute_magnetic_snap(Pos2::new(1880.0, 1000.0), work, hp, vp)
                .unwrap()
                .edge,
            DockEdge::Right
        );
        // Bottom closer than Left -> Bottom wins
        assert_eq!(
            compute_magnetic_snap(Pos2::new(60.0, 1020.0), work, hp, vp)
                .unwrap()
                .edge,
            DockEdge::Bottom
        );

        // Center snap threshold (~4% around 0.5)
        let near_mid = compute_magnetic_snap(Pos2::new(980.0, 30.0), work, hp, vp).unwrap();
        assert!(near_mid.snapped_center);
        assert!((near_mid.ratio - 0.5).abs() < 1e-4);

        let off_mid = compute_magnetic_snap(Pos2::new(700.0, 30.0), work, hp, vp).unwrap();
        assert!(!off_mid.snapped_center);
        assert!((off_mid.ratio - 0.5).abs() > 0.05);
    }

    #[test]
    fn offscreen_drag_clamp_keeps_24px_visible() {
        let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1040.0));
        let sz = Vec2::new(276.0, 32.0);
        // Far off left/top
        let c_tl = clamp_blob_in_work_area(Pos2::new(-500.0, -300.0), sz, work);
        let r_tl = Rect::from_center_size(c_tl, sz);
        assert!((r_tl.right() - work.left()) >= MIN_VISIBLE_PX - 0.01);
        assert!((r_tl.bottom() - work.top()) >= MIN_VISIBLE_PX - 0.01);
        // Far off right/bottom
        let c_br = clamp_blob_in_work_area(Pos2::new(2800.0, 1600.0), sz, work);
        let r_br = Rect::from_center_size(c_br, sz);
        assert!((work.right() - r_br.left()) >= MIN_VISIBLE_PX - 0.01);
        assert!((work.bottom() - r_br.top()) >= MIN_VISIBLE_PX - 0.01);
    }

    #[test]
    fn exact_rounded_rect_has_zero_corner_sliver_overshoot() {
        let rect = Rect::from_min_size(Pos2::new(40.0, 0.0), Vec2::new(356.0, 528.0));
        for edge in [
            DockEdge::Top,
            DockEdge::Bottom,
            DockEdge::Left,
            DockEdge::Right,
        ] {
            let pts = build_exact_rounded_rect(rect, Some(edge), 20.0);
            for p in &pts {
                assert!(
                    p.x >= rect.left() - 0.01
                        && p.x <= rect.right() + 0.01
                        && p.y >= rect.top() - 0.01
                        && p.y <= rect.bottom() + 0.01,
                    "point {:?} overshot rect {:?} on {:?}",
                    p,
                    rect,
                    edge
                );
            }
        }
    }
}
