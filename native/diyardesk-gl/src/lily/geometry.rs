//! Procedural 3D lily plant geometry generator for the `lily` native GL theme.
//!
//! Ported from Kenzamn/lily (`lily.html`) with exact deterministic LCG PRNG,
//! petal/leaf/bud/stem surfaces, stamens, anthers, edge hairs, and horizontal
//! connecting lines.
//!
//! Note: Upstream repository (`Kenzamn/lily`) currently does not include a
//! LICENSE file; preserve source attribution when redistributing.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LilyVertex {
    pub pos: [f32; 3],
    pub col: [f32; 3],
    pub vec: [f32; 3],
    pub sf: [f32; 2], // [seed, flag(0=base, 1=tip)]
}

#[derive(Clone, Copy, Debug)]
pub struct LilyPaletteColors {
    pub crimson: [f64; 3],
    pub pink: [f64; 3],
    pub pale: [f64; 3],
    pub deep: [f64; 3],
    pub nectar: [f64; 3],
    pub back_pink: [f64; 3],
    pub back_green: [f64; 3],
    pub wilt_y: [f64; 3],
    pub wilt_p: [f64; 3],
    pub leaf_d: [f64; 3],
    pub leaf_l: [f64; 3],
    pub stem_base: [f64; 3],
    pub bud_base: [f64; 3],
    pub bud_tip: [f64; 3],
    pub stamen_base: [f64; 3],
    pub stamen_tip: [f64; 3],
    pub anther_d: [f64; 3],
    pub anther_l: [f64; 3],
    pub hair_base: [f64; 3],
    pub hair_tip: [f64; 3],
    pub hair_wilt_base: [f64; 3],
    pub hair_leaf_base: [f64; 3],
    pub hair_leaf_tip: [f64; 3],
    pub conn_tint: [f64; 3],
}

pub fn palette_colors(palette: usize) -> LilyPaletteColors {
    match palette {
        // 1: Sakura Blossom (soft rose-pink, pearl edges, warm gold nectar)
        1 => LilyPaletteColors {
            crimson: [0.92, 0.36, 0.56],
            pink: [0.99, 0.64, 0.78],
            pale: [1.0, 0.94, 0.97],
            deep: [0.58, 0.14, 0.30],
            nectar: [0.98, 0.88, 0.42],
            back_pink: [0.88, 0.60, 0.72],
            back_green: [0.64, 0.72, 0.42],
            wilt_y: [0.90, 0.76, 0.48],
            wilt_p: [0.80, 0.54, 0.62],
            leaf_d: [0.11, 0.27, 0.12],
            leaf_l: [0.34, 0.54, 0.24],
            stem_base: [0.23, 0.42, 0.16],
            bud_base: [0.30, 0.48, 0.20],
            bud_tip: [0.96, 0.80, 0.84],
            stamen_base: [0.82, 0.88, 0.46],
            stamen_tip: [0.98, 0.86, 0.36],
            anther_d: [0.62, 0.28, 0.12],
            anther_l: [0.94, 0.58, 0.24],
            hair_base: [0.99, 0.88, 0.93],
            hair_tip: [1.0, 0.97, 0.99],
            hair_wilt_base: [0.95, 0.88, 0.68],
            hair_leaf_base: [0.48, 0.62, 0.34],
            hair_leaf_tip: [0.74, 0.84, 0.60],
            conn_tint: [1.0, 0.94, 0.96],
        },
        // 2: Royal Violet (deep amethyst, orchid pink-lavender, pale lilac edge)
        2 => LilyPaletteColors {
            crimson: [0.48, 0.14, 0.76],
            pink: [0.74, 0.42, 0.94],
            pale: [0.93, 0.86, 1.0],
            deep: [0.20, 0.03, 0.38],
            nectar: [0.92, 0.82, 0.38],
            back_pink: [0.56, 0.38, 0.72],
            back_green: [0.42, 0.60, 0.50],
            wilt_y: [0.78, 0.70, 0.40],
            wilt_p: [0.54, 0.36, 0.66],
            leaf_d: [0.08, 0.23, 0.16],
            leaf_l: [0.24, 0.46, 0.30],
            stem_base: [0.17, 0.36, 0.22],
            bud_base: [0.22, 0.42, 0.26],
            bud_tip: [0.78, 0.66, 0.92],
            stamen_base: [0.76, 0.84, 0.54],
            stamen_tip: [0.96, 0.84, 0.36],
            anther_d: [0.50, 0.18, 0.28],
            anther_l: [0.88, 0.52, 0.28],
            hair_base: [0.86, 0.76, 0.98],
            hair_tip: [0.96, 0.93, 1.0],
            hair_wilt_base: [0.88, 0.82, 0.68],
            hair_leaf_base: [0.38, 0.56, 0.44],
            hair_leaf_tip: [0.64, 0.78, 0.66],
            conn_tint: [0.90, 0.86, 1.0],
        },
        // 3: Amber Tiger Lily (burnt orange, saffron gold, espresso spots)
        3 => LilyPaletteColors {
            crimson: [0.88, 0.24, 0.06],
            pink: [0.98, 0.54, 0.16],
            pale: [1.0, 0.90, 0.72],
            deep: [0.34, 0.06, 0.01],
            nectar: [0.98, 0.88, 0.24],
            back_pink: [0.82, 0.46, 0.22],
            back_green: [0.62, 0.68, 0.26],
            wilt_y: [0.86, 0.70, 0.22],
            wilt_p: [0.66, 0.34, 0.16],
            leaf_d: [0.10, 0.24, 0.07],
            leaf_l: [0.30, 0.48, 0.16],
            stem_base: [0.21, 0.39, 0.12],
            bud_base: [0.28, 0.46, 0.14],
            bud_tip: [0.92, 0.78, 0.28],
            stamen_base: [0.84, 0.86, 0.34],
            stamen_tip: [0.99, 0.76, 0.18],
            anther_d: [0.46, 0.14, 0.03],
            anther_l: [0.86, 0.38, 0.09],
            hair_base: [0.99, 0.84, 0.66],
            hair_tip: [1.0, 0.95, 0.84],
            hair_wilt_base: [0.94, 0.84, 0.56],
            hair_leaf_base: [0.44, 0.58, 0.28],
            hair_leaf_tip: [0.68, 0.78, 0.48],
            conn_tint: [1.0, 0.93, 0.84],
        },
        // 4: Ivory Moonlight (porcelain white, champagne center, sage tint)
        4 => LilyPaletteColors {
            crimson: [0.84, 0.84, 0.86],
            pink: [0.95, 0.94, 0.91],
            pale: [1.0, 0.99, 0.97],
            deep: [0.54, 0.50, 0.48],
            nectar: [0.90, 0.84, 0.34],
            back_pink: [0.76, 0.78, 0.72],
            back_green: [0.58, 0.68, 0.44],
            wilt_y: [0.84, 0.78, 0.46],
            wilt_p: [0.72, 0.68, 0.60],
            leaf_d: [0.10, 0.24, 0.12],
            leaf_l: [0.28, 0.48, 0.26],
            stem_base: [0.20, 0.38, 0.18],
            bud_base: [0.28, 0.46, 0.20],
            bud_tip: [0.90, 0.90, 0.76],
            stamen_base: [0.80, 0.86, 0.48],
            stamen_tip: [0.97, 0.82, 0.28],
            anther_d: [0.58, 0.26, 0.08],
            anther_l: [0.92, 0.54, 0.18],
            hair_base: [0.94, 0.95, 0.92],
            hair_tip: [1.0, 1.0, 0.98],
            hair_wilt_base: [0.92, 0.88, 0.70],
            hair_leaf_base: [0.42, 0.58, 0.36],
            hair_leaf_tip: [0.68, 0.80, 0.62],
            conn_tint: [0.94, 0.96, 0.95],
        },
        // 0: Crimson Original (1:1 exact RGB palette from Kenzamn/lily)
        _ => LilyPaletteColors {
            crimson: [0.82, 0.07, 0.27],
            pink: [0.95, 0.33, 0.52],
            pale: [1.0, 0.86, 0.91],
            deep: [0.46, 0.01, 0.14],
            nectar: [0.90, 0.82, 0.22],
            back_pink: [0.80, 0.42, 0.55],
            back_green: [0.66, 0.70, 0.34],
            wilt_y: [0.88, 0.76, 0.26],
            wilt_p: [0.74, 0.40, 0.50],
            leaf_d: [0.10, 0.26, 0.08],
            leaf_l: [0.32, 0.52, 0.18],
            stem_base: [0.22, 0.42, 0.13],
            bud_base: [0.28, 0.46, 0.14],
            bud_tip: [0.88, 0.84, 0.30],
            stamen_base: [0.80, 0.86, 0.36],
            stamen_tip: [0.97, 0.80, 0.20],
            anther_d: [0.55, 0.20, 0.05],
            anther_l: [0.90, 0.50, 0.15],
            hair_base: [0.97, 0.80, 0.86],
            hair_tip: [1.0, 0.95, 0.96],
            hair_wilt_base: [0.95, 0.88, 0.60],
            hair_leaf_base: [0.45, 0.60, 0.30],
            hair_leaf_tip: [0.70, 0.80, 0.55],
            conn_tint: [1.0, 0.95, 0.93],
        },
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FlowerHead {
    /// Local stem-tip attachment point (pivot for falling tumble & regrowth sprout).
    pub pivot: [f32; 3],
    /// Local visual bloom center for accurate click hit-testing.
    #[allow(dead_code)]
    pub hit_center: [f32; 3],
    /// Normalized growth axis (used for gentle unfurl spin while regrowing).
    pub axis: [f32; 3],
    /// Approximate bloom radius in local plant units.
    #[allow(dead_code)]
    pub radius: f32,
    pub pts_start: usize,
    pub pts_count: usize,
    pub hair_start: usize,
    pub hair_count: usize,
}

pub struct LilySceneData {
    pub pts: Vec<LilyVertex>,
    pub hair: Vec<LilyVertex>,
    pub conn: Vec<LilyVertex>,
    pub static_pts_count: usize,
    pub static_hair_count: usize,
    pub heads: Vec<FlowerHead>,
}

pub(super) struct Rng {
    pub(super) s: u32,
}

impl Rng {
    pub(super) fn new(seed: u32) -> Self {
        Self { s: seed }
    }

    #[inline]
    pub(super) fn rand(&mut self) -> f64 {
        self.s = self.s.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.s as f64) / 4294967296.0
    }

    #[inline]
    pub(super) fn rnd(&mut self, a: f64, b: f64) -> f64 {
        a + self.rand() * (b - a)
    }
}

#[inline]
pub(super) fn clamp(x: f64, a: f64, b: f64) -> f64 {
    x.clamp(a, b)
}

#[inline]
pub(super) fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub(super) fn mix3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
pub(super) fn norm(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let d = if l == 0.0 { 1.0 } else { l };
    [v[0] / d, v[1] / d, v[2] / d]
}

#[inline]
pub(super) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
pub(super) fn hypot3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

#[inline]
pub(super) fn put(arr: &mut Vec<LilyVertex>, p: [f64; 3], c: [f64; 3], v: [f64; 3], seed: f64, flag: f64) {
    arr.push(LilyVertex {
        pos: [p[0] as f32, p[1] as f32, p[2] as f32],
        col: [c[0] as f32, c[1] as f32, c[2] as f32],
        vec: [v[0] as f32, v[1] as f32, v[2] as f32],
        sf: [seed as f32, flag as f32],
    });
}

pub(super) struct Frame {
    center: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    z: [f64; 3],
}

impl Frame {
    pub(super) fn new(center: [f64; 3], axis: [f64; 3]) -> Self {
        let z = norm(axis);
        let mut x = cross([0.0, 1.0, 0.0], z);
        if hypot3(x) < 1e-3 {
            x = [1.0, 0.0, 0.0];
        }
        x = norm(x);
        let y = cross(z, x);
        Self { center, x, y, z }
    }

    #[inline]
    pub(super) fn pt(&self, p: [f64; 3]) -> [f64; 3] {
        [
            self.center[0] + self.x[0] * p[0] + self.y[0] * p[1] + self.z[0] * p[2],
            self.center[1] + self.x[1] * p[0] + self.y[1] * p[1] + self.z[1] * p[2],
            self.center[2] + self.x[2] * p[0] + self.y[2] * p[1] + self.z[2] * p[2],
        ]
    }

    #[inline]
    pub(super) fn dir(&self, p: [f64; 3]) -> [f64; 3] {
        [
            self.x[0] * p[0] + self.y[0] * p[1] + self.z[0] * p[2],
            self.x[1] * p[0] + self.y[1] * p[1] + self.z[1] * p[2],
            self.x[2] * p[0] + self.y[2] * p[1] + self.z[2] * p[2],
        ]
    }
}

#[derive(Clone, Copy)]
struct PetalOpts {
    l: f64,
    w: f64,
    az: f64,
    phi0: f64,
    a1: f64,
    a2: f64,
    tw: f64,
    bend: f64,
    k: f64,
    ruf: f64,
    fr: f64,
    ph: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PetalMode {
    Lily,
    Wilt,
    Leaf,
}

struct PetalSurface {
    o: PetalOpts,
    r_arr: [f32; 141],
    z_arr: [f32; 141],
    ph_arr: [f32; 141],
    ca: f64,
    sa: f64,
}

impl PetalSurface {
    const N: usize = 140;

    fn new(o: PetalOpts) -> Self {
        let mut r_arr = [0.0f32; 141];
        let mut z_arr = [0.0f32; 141];
        let mut ph_arr = [0.0f32; 141];
        let mut r = 0.03 * o.l;
        let mut z = 0.0;
        let n_f = Self::N as f64;
        for i in 0..=Self::N {
            let u = i as f64 / n_f;
            let ph = o.phi0 + o.a1 * u + o.a2 * u * u * u;
            r_arr[i] = r as f32;
            z_arr[i] = z as f32;
            ph_arr[i] = ph as f32;
            r += ph.sin() * o.l / n_f;
            z += ph.cos() * o.l / n_f;
        }
        Self {
            o,
            r_arr,
            z_arr,
            ph_arr,
            ca: o.az.cos(),
            sa: o.az.sin(),
        }
    }

    #[inline]
    fn width(&self, u: f64) -> f64 {
        let uc = clamp(u, 0.0, 1.0);
        self.o.w * (PI * uc.powf(0.78)).sin().max(0.0).powf(0.72)
    }

    #[inline]
    fn pos(&self, u: f64, v: f64) -> [f64; 3] {
        let uc = clamp(u, 0.0, 1.0);
        let f = uc * (Self::N as f64);
        let i = (Self::N - 1).min(f as usize);
        let t = f - i as f64;
        let rr = self.r_arr[i] as f64 + (self.r_arr[i + 1] as f64 - self.r_arr[i] as f64) * t;
        let zz = self.z_arr[i] as f64 + (self.z_arr[i + 1] as f64 - self.z_arr[i] as f64) * t;
        let ph = self.ph_arr[i] as f64 + (self.ph_arr[i + 1] as f64 - self.ph_arr[i] as f64) * t;
        let w = self.width(uc);
        let nr = -ph.cos();
        let nz = ph.sin();
        let tw = self.o.tw * uc;
        let ct = tw.cos();
        let st = tw.sin();
        let off = w
            * (-self.o.k * v * v
                + self.o.ruf
                    * (uc * self.o.fr + self.o.ph + v * 1.3).sin()
                    * v
                    * v
                    * smooth(0.15, 0.6, uc)
                + self.o.ruf
                    * 0.5
                    * (uc * self.o.fr * 2.3 + self.o.ph * 2.0 - v * 2.0).sin()
                    * v.abs()
                    * v
                    * v
                    * uc
                - 0.10 * (-(v * v) / 0.02).exp());
        let sv = v * w;
        let side_amt = sv * ct - off * st;
        let n_amt = sv * st + off * ct;
        let rad = rr + nr * n_amt;
        let zloc = zz + nz * n_amt;
        let tang = side_amt + self.o.bend * uc * uc * self.o.l;
        [
            self.ca * rad - self.sa * tang,
            self.sa * rad + self.ca * tang,
            zloc,
        ]
    }

    #[inline]
    fn inner(&self, u: f64) -> [f64; 3] {
        let i = (clamp(u, 0.0, 1.0) * (Self::N as f64)).round() as usize;
        let ph = self.ph_arr[i.min(Self::N)] as f64;
        [-ph.cos() * self.ca, -ph.cos() * self.sa, ph.sin()]
    }
}

pub(super) fn light_dir() -> [f64; 3] {
    norm([-0.35, 0.55, 0.78])
}

#[allow(clippy::too_many_arguments)]
fn add_petal(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    hair: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &LilyPaletteColors,
    light: [f64; 3],
    fr: &Frame,
    o: PetalOpts,
    mode: PetalMode,
    n_pts: usize,
    n_hair: usize,
) {
    let s = PetalSurface::new(o);
    let mut spots: Vec<[f64; 3]> = Vec::new();
    if mode != PetalMode::Leaf {
        let sc = if mode == PetalMode::Lily { 110 } else { 40 };
        spots.reserve(sc);
        for _ in 0..sc {
            spots.push([
                0.07 + 0.62 * rng.rand().powf(1.25),
                rng.rnd(-0.8, 0.8),
                rng.rnd(0.004, 0.011) * o.l,
            ]);
        }
    }

    for i in 0..n_pts {
        let u = rng.rand().powf(0.85);
        let v = rng.rnd(-1.0, 1.0);
        let av = v.abs();
        let p = s.pos(u, v);
        let e = 0.004;
        let pu = s.pos(u + e, v);
        let pv = s.pos(u, v + e);
        let mut nl = norm(cross(
            [pu[0] - p[0], pu[1] - p[1], pu[2] - p[2]],
            [pv[0] - p[0], pv[1] - p[1], pv[2] - p[2]],
        ));
        let ni = s.inner(u);
        if nl[0] * ni[0] + nl[1] * ni[1] + nl[2] * ni[2] < 0.0 {
            nl = [-nl[0], -nl[1], -nl[2]];
        }
        let mut n = fr.dir(nl);
        let wpos = fr.pt(p);
        let front = n[2] > 0.0;
        if !front {
            n = [-n[0], -n[1], -n[2]];
        }
        let mut c = match mode {
            PetalMode::Leaf => {
                let mut col = mix3(pal.leaf_d, pal.leaf_l, 0.25 + 0.5 * rng.rand() * u);
                if av < 0.06 {
                    col = mix3(col, pal.leaf_l, 0.6);
                }
                col
            }
            PetalMode::Wilt => {
                let mut col = mix3(
                    pal.wilt_y,
                    pal.wilt_p,
                    smooth(0.25, 0.9, av) * 0.8 + 0.15 * (u * 9.0 + v * 3.0).sin(),
                );
                col = mix3(col, pal.pale, smooth(0.86, 1.0, av) * 0.8);
                col
            }
            PetalMode::Lily if front => {
                let mut col = mix3(pal.crimson, pal.pink, smooth(0.3, 0.85, av));
                if av < 0.12 && u > 0.25 {
                    col = mix3(col, pal.deep, 0.35 * (1.0 - av / 0.12));
                }
                col = mix3(
                    col,
                    pal.pale,
                    smooth(0.8, 1.0, av).max(smooth(0.86, 1.0, u) * 0.6),
                );
                let nect =
                    (1.0 - smooth(0.12, 0.5, u)) * (1.0 - smooth(0.08, 0.3 + 0.2 * (1.0 - u), av));
                col = mix3(col, pal.nectar, nect);
                col
            }
            PetalMode::Lily => {
                let mut col = mix3(
                    pal.back_pink,
                    pal.back_green,
                    (1.0 - smooth(0.0, 0.35, av)) * 0.75,
                );
                col = mix3(col, pal.pale, smooth(0.8, 1.0, av) * 0.7);
                col
            }
        };

        if mode != PetalMode::Leaf && (front || mode == PetalMode::Wilt) {
            let w = s.width(u);
            for sp in &spots {
                let du = (u - sp[0]) * o.l;
                let dv = (v - sp[1]) * w;
                if du * du * 0.5 + dv * dv < sp[2] * sp[2] {
                    c = mix3(
                        c,
                        pal.deep,
                        if mode == PetalMode::Lily { 0.9 } else { 0.5 },
                    );
                    break;
                }
            }
        }

        let diff = (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).max(0.0);
        let mut sh =
            (0.36 + 0.8 * diff) * (0.55 + 0.45 * smooth(0.0, 0.3, u)) * (0.84 + 0.3 * rng.rand());
        if rng.rand() < 0.04 {
            sh *= 1.5;
        }
        c = [
            (c[0] * sh).min(1.0),
            (c[1] * sh).min(1.0),
            (c[2] * sh).min(1.0),
        ];
        put(pts, wpos, c, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        if i % 14 == 0 {
            surf_samples.push(wpos);
        }
    }

    for _ in 0..n_hair {
        let u = 0.06 + 0.94 * rng.rand().powf(0.8);
        let v = if rng.rand() < 0.5 { -1.0 } else { 1.0 };
        let p = s.pos(u, v);
        let q = s.pos((u + 0.03 * rng.rnd(-1.0, 2.0)).min(1.02), v * 1.3);
        let d0 = norm([q[0] - p[0], q[1] - p[1], q[2] - p[2]]);
        let d = norm([
            d0[0] + rng.rnd(-0.45, 0.45),
            d0[1] + rng.rnd(-0.45, 0.45),
            d0[2] + rng.rnd(-0.45, 0.45),
        ]);
        let len = o.l
            * rng.rnd(0.025, 0.075)
            * if rng.rand() < 0.08 { 2.2 } else { 1.0 }
            * if mode == PetalMode::Leaf { 0.6 } else { 1.0 };
        let wpos = fr.pt(p);
        let vd = fr.dir(d);
        let hv = [vd[0] * len, vd[1] * len, vd[2] * len];
        let base = match mode {
            PetalMode::Leaf => pal.hair_leaf_base,
            PetalMode::Wilt => pal.hair_wilt_base,
            PetalMode::Lily => pal.hair_base,
        };
        let tip = if mode == PetalMode::Leaf {
            pal.hair_leaf_tip
        } else {
            pal.hair_tip
        };
        let seed = rng.rand();
        put(hair, wpos, base, hv, seed, 0.0);
        put(hair, wpos, tip, hv, seed, 1.0);
    }
}

fn petal_opts(rng: &mut Rng, l: f64, az: f64, inner: bool, droop: bool) -> PetalOpts {
    PetalOpts {
        l: l * rng.rnd(0.9, 1.06),
        w: l * if inner {
            rng.rnd(0.2, 0.235)
        } else {
            rng.rnd(0.15, 0.18)
        },
        az,
        phi0: if droop {
            rng.rnd(0.05, 0.25)
        } else {
            rng.rnd(0.7, 0.9)
        },
        a1: if droop {
            rng.rnd(0.3, 0.7)
        } else {
            rng.rnd(0.9, 1.25)
        },
        a2: if droop {
            rng.rnd(0.2, 1.2)
        } else {
            rng.rnd(1.2, 2.3)
        },
        tw: rng.rnd(-1.0, 1.0),
        bend: rng.rnd(-0.18, 0.18),
        k: rng.rnd(0.22, 0.4),
        ruf: rng.rnd(0.16, 0.3),
        fr: rng.rnd(16.0, 26.0),
        ph: rng.rnd(0.0, TAU),
    }
}

fn add_stamens(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    pal: &LilyPaletteColors,
    fr: &Frame,
    l: f64,
    density: f64,
) {
    let base = rng.rnd(0.0, TAU);
    let fil_n = ((520.0 * density).round() as usize).max(120);
    let anth_n_pist = ((160.0 * density).round() as usize).max(50);
    let anth_n_stam = ((420.0 * density).round() as usize).max(110);

    for i in 0..7 {
        let pist = i == 6;
        let a = if pist {
            rng.rnd(0.0, TAU)
        } else {
            base + i as f64 * TAU / 6.0 + rng.rnd(-0.25, 0.25)
        };
        let len = l * if pist { 0.78 } else { rng.rnd(0.55, 0.68) };
        let spread = if pist { 0.12 } else { rng.rnd(0.28, 0.42) };
        let ca = a.cos();
        let sa = a.sin();
        let at = |t: f64| -> [f64; 3] {
            let r = spread * len * t * t;
            let z = len * t * (1.0 - 0.15 * t);
            [ca * r, sa * r, z]
        };

        for _ in 0..fil_n {
            let t = rng.rand();
            let p = at(t);
            let j = 0.007 * l;
            let c = if pist {
                pal.stamen_base
            } else {
                mix3(pal.stamen_base, pal.stamen_tip, t)
            };
            let sh = rng.rnd(0.7, 1.15);
            let jp = [
                p[0] + rng.rnd(-j, j),
                p[1] + rng.rnd(-j, j),
                p[2] + rng.rnd(-j, j),
            ];
            let cc = [
                (c[0] * sh).min(1.0),
                (c[1] * sh).min(1.0),
                (c[2] * sh).min(1.0),
            ];
            put(pts, fr.pt(jp), cc, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        }

        let tip = at(1.0);
        let t0 = at(0.96);
        let ax = norm([tip[0] - t0[0], tip[1] - t0[1], tip[2] - t0[2]]);
        let side = norm(cross(ax, [ca, sa, 0.3]));
        let count = if pist { anth_n_pist } else { anth_n_stam };
        for _ in 0..count {
            let s = rng.rnd(-1.0, 1.0);
            let th = rng.rnd(0.0, TAU);
            let rr = (if pist { 0.022 } else { 0.02 }) * l * (1.0 - s * s).max(0.0).sqrt();
            let along = if pist { ax } else { side };
            let other = if pist { side } else { ax };
            let o2 = cross(along, other);
            let hl = (if pist { 0.02 } else { 0.075 }) * l;
            let p = [
                tip[0] + along[0] * s * hl + (o2[0] * th.cos() + other[0] * th.sin()) * rr,
                tip[1] + along[1] * s * hl + (o2[1] * th.cos() + other[1] * th.sin()) * rr,
                tip[2] + along[2] * s * hl + (o2[2] * th.cos() + other[2] * th.sin()) * rr,
            ];
            let c = if pist {
                [0.45, 0.50, 0.22]
            } else {
                mix3(pal.anther_d, pal.anther_l, rng.rand())
            };
            put(pts, fr.pt(p), c, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_lily(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    hair: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &LilyPaletteColors,
    light: [f64; 3],
    center: [f64; 3],
    axis: [f64; 3],
    l: f64,
    wilt: bool,
    n_base: usize,
    density: f64,
) {
    let fr = Frame::new(center, axis);
    let base = rng.rnd(0.0, TAU);
    let n = ((n_base as f64) * density).round() as usize;
    let h_n = (((if wilt { 400.0 } else { 700.0 }) * density.sqrt()).round() as usize).max(60);
    for k in 0..2 {
        for i in 0..3 {
            let az = base + i as f64 * TAU / 3.0 + if k != 0 { TAU / 6.0 } else { 0.0 } + rng.rnd(-0.12, 0.12);
            let opts = petal_opts(rng, l, az, k == 1, wilt);
            let mode = if wilt {
                PetalMode::Wilt
            } else {
                PetalMode::Lily
            };
            let pn = if k != 0 { n } else { ((n as f64) * 0.8) as usize };
            add_petal(rng, pts, hair, surf_samples, pal, light, &fr, opts, mode, pn, h_n);
        }
    }
    if !wilt {
        add_stamens(rng, pts, pal, &fr, l, density);
    }
}

#[allow(clippy::too_many_arguments)]
fn add_leaf(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    hair: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &LilyPaletteColors,
    light: [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    az: f64,
    l: f64,
    density: f64,
) {
    let fr = Frame::new(origin, axis);
    let opts = PetalOpts {
        l,
        w: l * 0.13,
        az,
        phi0: rng.rnd(0.9, 1.3),
        a1: rng.rnd(0.2, 0.6),
        a2: rng.rnd(0.0, 0.5),
        tw: rng.rnd(-0.5, 0.5),
        bend: rng.rnd(-0.1, 0.1),
        k: 0.5,
        ruf: 0.05,
        fr: 9.0,
        ph: rng.rnd(0.0, TAU),
    };
    let n_pts = ((6500.0 * density).round() as usize).max(1200);
    let n_hair = ((160.0 * density.sqrt()).round() as usize).max(40);
    add_petal(rng, pts, hair, surf_samples, pal, light, &fr, opts, PetalMode::Leaf, n_pts, n_hair);
}

#[allow(clippy::too_many_arguments)]
fn add_bud(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    hair: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &LilyPaletteColors,
    light: [f64; 3],
    center: [f64; 3],
    axis: [f64; 3],
    l: f64,
    density: f64,
) {
    let fr = Frame::new(center, axis);
    let n_pts = ((9000.0 * density).round() as usize).max(1600);
    for i in 0..n_pts {
        let s = rng.rand();
        let th = rng.rnd(0.0, TAU);
        let rib = (3.0 * th).cos();
        let rad = 0.17 * l * (PI * s.powf(0.72)).sin().max(0.0).powf(0.8) * (1.0 + 0.1 * rib);
        let p = fr.pt([rad * th.cos(), rad * th.sin(), s * l]);
        let mut n = fr.dir(norm([th.cos(), th.sin(), 0.25 - s * 0.5]));
        if n[2] < 0.0 {
            n = [-n[0], -n[1], -n[2]];
        }
        let mut c = mix3(pal.bud_base, pal.bud_tip, smooth(0.05, 0.55, s));
        if rib < -0.75 {
            c = mix3(c, [0.3, 0.4, 0.1], 0.6);
        }
        let sh = (0.3 + 0.8 * (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).max(0.0))
            * rng.rnd(0.85, 1.15);
        let cc = [
            (c[0] * sh).min(1.0),
            (c[1] * sh).min(1.0),
            (c[2] * sh).min(1.0),
        ];
        put(pts, p, cc, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        if i % 14 == 0 {
            surf_samples.push(p);
        }
        if i % 22 == 0 {
            let d0 = norm([
                th.cos() + rng.rnd(-0.4, 0.4),
                th.sin() + rng.rnd(-0.4, 0.4),
                rng.rnd(-0.3, 0.5),
            ]);
            let dv = fr.dir(d0);
            // Match upstream Kenzamn/lily exact PRNG call sequence:
            // `.map(x => x * L * rnd(0.02, 0.05))` draws one random scalar per axis.
            let d = [
                dv[0] * l * rng.rnd(0.02, 0.05),
                dv[1] * l * rng.rnd(0.02, 0.05),
                dv[2] * l * rng.rnd(0.02, 0.05),
            ];
            let seed = rng.rand();
            put(hair, p, pal.hair_wilt_base, d, seed, 0.0);
            put(hair, p, [1.0, 1.0, 0.85], d, seed, 1.0);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_stem(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &LilyPaletteColors,
    light: [f64; 3],
    a: [f64; 3],
    ctrl: [f64; 3],
    b: [f64; 3],
    rad: f64,
    density: f64,
) {
    let n_pts = ((4200.0 * density).round() as usize).max(900);
    for i in 0..n_pts {
        let t = rng.rand();
        let m = 1.0 - t;
        let th = rng.rnd(0.0, TAU);
        let c = [
            m * m * a[0] + 2.0 * m * t * ctrl[0] + t * t * b[0],
            m * m * a[1] + 2.0 * m * t * ctrl[1] + t * t * b[1],
            m * m * a[2] + 2.0 * m * t * ctrl[2] + t * t * b[2],
        ];
        let n = [th.cos(), 0.0, th.sin()];
        let p = [c[0] + n[0] * rad, c[1], c[2] + n[2] * rad];
        let sh = (0.25 + 0.75 * (n[0] * light[0] + n[2].abs() * light[2]).max(0.0))
            * rng.rnd(0.8, 1.15);
        let col = [
            pal.stem_base[0] * sh,
            pal.stem_base[1] * sh,
            pal.stem_base[2] * sh,
        ];
        put(pts, p, col, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        if i % 40 == 0 {
            surf_samples.push(p);
        }
    }
}

/// Builds the full deterministic lily scene matching Kenzamn/lily bit-for-bit.
///
/// Full point density is always preserved (even when `_low_mode` is true) so petals,
/// stems, and buds never show sparse black pinholes; static GPU buffers render in <0.5ms.
pub fn build_scene(palette: usize, _low_mode: bool) -> LilySceneData {
    let (scene, _s_end) = build_scene_with_rng_trace(palette);
    scene
}

pub(crate) fn build_scene_with_rng_trace(palette: usize) -> (LilySceneData, u32) {
    let density: f64 = 1.0;
    let pal = palette_colors(palette);
    let light = light_dir();
    let mut rng = Rng::new(20261110);

    let mut pts = Vec::with_capacity(373_060);
    let mut hair = Vec::with_capacity(32_420);
    let conn_target = 6000;
    let mut conn = Vec::with_capacity(conn_target * 2);
    let mut surf_samples: Vec<[f64; 3]> = Vec::with_capacity(30_000);

    let root = [0.12, -2.5, -0.35];
    let flowers: [([f64; 3], [f64; 3], f64); 3] = [
        ([-0.52, 0.80, 0.00], [-0.72, 0.28, 0.63], 1.15),
        ([0.52, 0.18, 0.28], [0.30, 0.02, 0.95], 1.20),
        ([-0.60, -0.85, 0.12], [-0.42, -0.50, 0.75], 1.18),
    ];
    let wilt = ([0.78, -0.80, -0.10], [0.22, -0.95, 0.20], 0.95);
    let bud = ([0.34, 1.20, -0.30], [0.25, 0.95, 0.15], 0.72);

    for (c, a, _) in flowers.iter().copied().chain([wilt, bud]) {
        let ax = norm(a);
        let back = [c[0] - ax[0] * 0.7, c[1] - ax[1] * 0.7 - 0.3, c[2] - ax[2] * 0.7];
        add_stem(&mut rng, &mut pts, &mut surf_samples, &pal, light, c, back, root, 0.032, density);
    }

    add_leaf(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, [0.05, 0.75, -0.3], [0.2, 0.9, 0.3], 0.3, 0.9, density);
    add_leaf(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, [0.1, -0.2, -0.3], [-0.1, 0.9, 0.3], 2.6, 0.85, density);
    add_leaf(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, [0.2, -0.5, -0.35], [0.5, 0.7, 0.3], 0.0, 0.95, density);
    add_leaf(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, [0.1, -1.4, -0.3], [-0.5, 0.6, 0.4], 3.3, 0.8, density);
    add_leaf(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, [0.55, 0.9, -0.4], [0.6, 0.6, 0.2], 0.4, 0.7, density);

    let static_pts_count = pts.len();
    let static_hair_count = hair.len();
    let mut heads: Vec<FlowerHead> = Vec::with_capacity(5);

    // Bud (pluckable head)
    let p0 = pts.len();
    let h0 = hair.len();
    add_bud(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, bud.0, bud.1, bud.2, density);
    let bax = norm(bud.1);
    heads.push(FlowerHead {
        pivot: [bud.0[0] as f32, bud.0[1] as f32, bud.0[2] as f32],
        hit_center: [
            (bud.0[0] + bax[0] * bud.2 * 0.5) as f32,
            (bud.0[1] + bax[1] * bud.2 * 0.5) as f32,
            (bud.0[2] + bax[2] * bud.2 * 0.5) as f32,
        ],
        axis: [bax[0] as f32, bax[1] as f32, bax[2] as f32],
        radius: (bud.2 * 0.42) as f32,
        pts_start: p0,
        pts_count: pts.len() - p0,
        hair_start: h0,
        hair_count: hair.len() - h0,
    });

    // Wilted drooping lily (pluckable head)
    let pw = pts.len();
    let hw = hair.len();
    add_lily(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, wilt.0, wilt.1, wilt.2, true, 9000, density);
    let wax = norm(wilt.1);
    heads.push(FlowerHead {
        pivot: [wilt.0[0] as f32, wilt.0[1] as f32, wilt.0[2] as f32],
        hit_center: [
            (wilt.0[0] + wax[0] * wilt.2 * 0.48) as f32,
            (wilt.0[1] + wax[1] * wilt.2 * 0.48) as f32,
            (wilt.0[2] + wax[2] * wilt.2 * 0.48) as f32,
        ],
        axis: [wax[0] as f32, wax[1] as f32, wax[2] as f32],
        radius: (wilt.2 * 0.48) as f32,
        pts_start: pw,
        pts_count: pts.len() - pw,
        hair_start: hw,
        hair_count: hair.len() - hw,
    });

    // Three fully bloomed lilies (pluckable heads)
    for (c, a, l) in flowers {
        let pf = pts.len();
        let hf = hair.len();
        add_lily(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, c, a, l, false, 15000, density);
        let ax = norm(a);
        heads.push(FlowerHead {
            pivot: [c[0] as f32, c[1] as f32, c[2] as f32],
            hit_center: [
                (c[0] + ax[0] * l * 0.24) as f32,
                (c[1] + ax[1] * l * 0.24) as f32,
                (c[2] + ax[2] * l * 0.24) as f32,
            ],
            axis: [ax[0] as f32, ax[1] as f32, ax[2] as f32],
            radius: (l * 0.56) as f32,
            pts_start: pf,
            pts_count: pts.len() - pf,
            hair_start: hf,
            hair_count: hair.len() - hf,
        });
    }

    // Horizontal connecting lines between nearby surface samples
    let bh = 0.022;
    let mut bins: HashMap<i32, Vec<usize>> = HashMap::new();
    for (i, p) in surf_samples.iter().enumerate() {
        let k = (p[1] / bh).floor() as i32;
        bins.entry(k).or_default().push(i);
    }

    let mut made = 0usize;
    let mut guard = 0usize;
    let sample_len = surf_samples.len();
    if sample_len > 0 {
        while made < conn_target && guard < 200_000 {
            guard += 1;
            let a = surf_samples[(rng.rand() * sample_len as f64) as usize];
            let bin_k = (a[1] / bh).floor() as i32 + ((rng.rand() * 3.0) as i32) - 1;
            let Some(row) = bins.get(&bin_k) else {
                continue;
            };
            let b = surf_samples[row[(rng.rand() * row.len() as f64) as usize]];
            let dx = (a[0] - b[0]).abs();
            if !(0.25..=1.3).contains(&dx) {
                continue;
            }
            let z = a[2].min(b[2]) - rng.rnd(0.2, 0.5);
            let g = rng.rnd(0.3, 0.9);
            let col = [
                g * pal.conn_tint[0],
                g * pal.conn_tint[1],
                g * pal.conn_tint[2],
            ];
            put(&mut conn, [a[0], a[1], z], col, [0.0, 0.0, 0.0], rng.rand(), 0.0);
            put(&mut conn, [b[0], b[1], z], col, [0.0, 0.0, 0.0], rng.rand(), 0.0);
            made += 1;
        }
    }

    let s_end = rng.s;
    (
        LilySceneData {
            pts,
            hair,
            conn,
            static_pts_count,
            static_hair_count,
            heads,
        },
        s_end,
    )
}
