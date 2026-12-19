//! Procedural 3D jasmine vine geometry generator for the `lily` native GL theme.
//!
//! Ported from Kenzamn/jasmine (`index.html`) with exact deterministic LCG PRNG
//! parity (`_s = 20261207`), five star-shaped flowers, three pink ribbed buds,
//! compound leaves with pointed leaflets, branching vine stems, calyx spikes,
//! petal edge fuzz, and 6,000 horizontal connecting lines.
//!
//! Note: Upstream repository (`Kenzamn/jasmine`) currently does not include a
//! LICENSE file; preserve source attribution when redistributing.

use super::geometry::{
    clamp, cross, hypot3, light_dir, mix3, norm, put, smooth, FlowerHead, Frame, LilySceneData,
    LilyVertex, Rng,
};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug)]
struct JasminePalette {
    white: [f64; 3],
    throat: [f64; 3],
    blush: [f64; 3],
    tube_mid: [f64; 3],
    bud_d: [f64; 3],
    bud_l: [f64; 3],
    sepal: [f64; 3],
    leaf_d: [f64; 3],
    leaf_l: [f64; 3],
    stem: [f64; 3],
    conn_tint: [f64; 3],
}

fn jasmine_palette(palette: usize) -> JasminePalette {
    match palette {
        // 1: Sakura Pink
        1 => JasminePalette {
            white: [1.0, 0.89, 0.93],
            throat: [0.98, 0.86, 0.44],
            blush: [0.96, 0.46, 0.66],
            tube_mid: [0.92, 0.40, 0.60],
            bud_d: [0.76, 0.14, 0.36],
            bud_l: [0.98, 0.56, 0.72],
            sepal: [0.42, 0.60, 0.28],
            leaf_d: [0.08, 0.24, 0.10],
            leaf_l: [0.28, 0.50, 0.22],
            stem: [0.20, 0.38, 0.14],
            conn_tint: [1.0, 0.92, 0.96],
        },
        // 2: Royal Violet
        2 => JasminePalette {
            white: [0.92, 0.87, 1.0],
            throat: [0.95, 0.85, 0.46],
            blush: [0.68, 0.42, 0.92],
            tube_mid: [0.62, 0.34, 0.84],
            bud_d: [0.42, 0.12, 0.66],
            bud_l: [0.78, 0.56, 0.96],
            sepal: [0.36, 0.54, 0.34],
            leaf_d: [0.06, 0.21, 0.15],
            leaf_l: [0.22, 0.44, 0.30],
            stem: [0.16, 0.34, 0.20],
            conn_tint: [0.90, 0.86, 1.0],
        },
        // 3: Amber Gold
        3 => JasminePalette {
            white: [1.0, 0.95, 0.82],
            throat: [0.99, 0.78, 0.22],
            blush: [0.96, 0.58, 0.24],
            tube_mid: [0.92, 0.50, 0.20],
            bud_d: [0.72, 0.26, 0.08],
            bud_l: [0.96, 0.66, 0.28],
            sepal: [0.44, 0.58, 0.24],
            leaf_d: [0.08, 0.23, 0.07],
            leaf_l: [0.28, 0.48, 0.18],
            stem: [0.20, 0.36, 0.11],
            conn_tint: [1.0, 0.93, 0.84],
        },
        // 4: Ivory Moonlight
        4 => JasminePalette {
            white: [1.0, 0.99, 0.97],
            throat: [0.94, 0.89, 0.54],
            blush: [0.92, 0.90, 0.86],
            tube_mid: [0.84, 0.82, 0.76],
            bud_d: [0.58, 0.56, 0.48],
            bud_l: [0.88, 0.86, 0.76],
            sepal: [0.42, 0.58, 0.30],
            leaf_d: [0.07, 0.22, 0.11],
            leaf_l: [0.24, 0.46, 0.24],
            stem: [0.18, 0.36, 0.15],
            conn_tint: [0.95, 0.96, 0.94],
        },
        // 0: Original White & Pink-Blush (1:1 exact RGB palette from Kenzamn/jasmine)
        _ => JasminePalette {
            white: [1.0, 0.985, 0.95],
            throat: [0.97, 0.88, 0.45],
            blush: [0.98, 0.78, 0.86],
            tube_mid: [0.95, 0.58, 0.72],
            bud_d: [0.78, 0.22, 0.38],
            bud_l: [0.96, 0.62, 0.74],
            sepal: [0.45, 0.62, 0.28],
            leaf_d: [0.07, 0.24, 0.09],
            leaf_l: [0.26, 0.5, 0.2],
            stem: [0.2, 0.38, 0.12],
            conn_tint: [1.0, 0.95, 0.93],
        },
    }
}

pub fn jasmine_accent(palette: usize) -> [f32; 3] {
    let p = jasmine_palette(palette);
    [p.bud_d[0] as f32, p.bud_d[1] as f32, p.bud_d[2] as f32]
}

#[inline]
fn add3(a: [f64; 3], b: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

#[inline]
fn shade(rng: &mut Rng, light: [f64; 3], c: [f64; 3], n: [f64; 3]) -> [f64; 3] {
    let d = (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).abs();
    let mut s = (0.42 + 0.75 * d) * (0.86 + 0.28 * rng.rand());
    if rng.rand() < 0.04 {
        s *= 1.45;
    }
    [
        (c[0] * s).min(1.0),
        (c[1] * s).min(1.0),
        (c[2] * s).min(1.0),
    ]
}

#[allow(clippy::too_many_arguments)]
fn add_surf<F, G>(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    light: [f64; 3],
    fr: Option<&Frame>,
    pos: F,
    n_pts: usize,
    u_exp: f64,
    mut col_fn: G,
) where
    F: Fn(f64, f64) -> [f64; 3],
    G: FnMut(&mut Rng, f64, f64) -> [f64; 3],
{
    let e = 0.004;
    for i in 0..n_pts {
        let u = rng.rand().powf(u_exp);
        let v = rng.rnd(-1.0, 1.0);
        let p = pos(u, v);
        let pu = pos(if u > 0.99 { u - e } else { u + e }, v);
        let pv = pos(u, if v > 0.99 { v - e } else { v + e });
        let mut n = norm(cross(
            [pu[0] - p[0], pu[1] - p[1], pu[2] - p[2]],
            [pv[0] - p[0], pv[1] - p[1], pv[2] - p[2]],
        ));
        if n[2] < 0.0 {
            n = [-n[0], -n[1], -n[2]];
        }
        let w = match fr {
            Some(f) => f.pt(p),
            None => p,
        };
        let dn = match fr {
            Some(f) => f.dir(n),
            None => n,
        };
        let c = col_fn(rng, u, v);
        let sc = shade(rng, light, c, dn);
        put(pts, w, sc, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        if i % 14 == 0 {
            surf_samples.push(w);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_jasmine(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    hair: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &JasminePalette,
    light: [f64; 3],
    cen: [f64; 3],
    axis: [f64; 3],
    l: f64,
) {
    let fr = Frame::new(cen, axis);
    let tube_len = l * 0.78;
    let petal_len = l * 0.64;
    let rot = rng.rnd(0.0, TAU);

    // Floral tube
    for i in 0..1500 {
        let s = rng.rand();
        let th = rng.rnd(0.0, TAU);
        let r = l * (0.03 + 0.028 * s * s * s);
        let n = [th.cos(), th.sin(), 0.0];
        let mut c = mix3([0.5, 0.68, 0.34], [1.0, 0.96, 0.94], smooth(0.0, 0.3, s));
        c = mix3(
            c,
            pal.tube_mid,
            0.55 * smooth(0.12, 0.45, s) * (1.0 - smooth(0.75, 1.0, s)),
        );
        let p = fr.pt([r * n[0], r * n[1], s * tube_len]);
        let sc = shade(rng, light, c, fr.dir(n));
        put(pts, p, sc, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        if i % 14 == 0 {
            surf_samples.push(p);
        }
    }

    // Five star-shaped petals
    for k in 0..5 {
        let az = rot + k as f64 * TAU / 5.0 + rng.rnd(-0.07, 0.07);
        let ca = az.cos();
        let sa = az.sin();
        let lift = rng.rnd(0.0, 0.22);
        let cup = rng.rnd(0.1, 0.3);
        let ph = rng.rnd(0.0, TAU);
        let hwm = petal_len * rng.rnd(0.2, 0.25);
        let hw = |u: f64| -> f64 {
            hwm * (PI * clamp(u, 0.0, 1.0).powf(0.7)).sin().max(0.0).powf(0.8)
        };
        let pos = |u: f64, v: f64| -> [f64; 3] {
            let w = hw(u);
            let a = v * w;
            let r = l * 0.05 + u * petal_len * lift.cos();
            let z = tube_len
                + petal_len * (lift * u - 0.06 * u * u)
                + cup * w * v * v
                + 0.025 * petal_len * (u * 8.0 + ph + v * 2.0).sin();
            [ca * r - sa * a, sa * r + ca * a, z]
        };

        add_surf(
            rng,
            pts,
            surf_samples,
            light,
            Some(&fr),
            pos,
            1700,
            0.9,
            |_rng, u, v| {
                let av = v.abs();
                let mut c = mix3(pal.white, pal.throat, (1.0 - smooth(0.0, 0.22, u)) * 0.8);
                c = mix3(
                    c,
                    pal.blush,
                    0.35 * smooth(0.55, 1.0, u) * smooth(0.5, 1.0, av),
                );
                let vein = (-((av - 0.45) / 0.05).powi(2)).exp() + (-(v / 0.05).powi(2)).exp();
                let m = 1.0 - 0.12 * vein * smooth(0.1, 0.4, u);
                [c[0] * m, c[1] * m, c[2] * m]
            },
        );

        // Fine edge fuzz
        for _ in 0..40 {
            let u = 0.1 + 0.9 * rng.rand();
            let v = if rng.rand() < 0.5 { -1.0 } else { 1.0 };
            let pp = pos(u, v);
            let d = norm([rng.rnd(-1.0, 1.0), rng.rnd(-1.0, 1.0), rng.rnd(-0.2, 1.0)]);
            let len = petal_len * rng.rnd(0.03, 0.07);
            let wpos = fr.pt(pp);
            let vd = fr.dir(d);
            let hv = [vd[0] * len, vd[1] * len, vd[2] * len];
            let seed = rng.rand();
            put(hair, wpos, [0.98, 0.95, 0.9], hv, seed, 0.0);
            put(hair, wpos, [1.0, 1.0, 1.0], hv, seed, 1.0);
        }
    }

    // Two inner anthers
    for _ in 0..2 {
        let a = rng.rnd(0.0, TAU);
        for _ in 0..120 {
            let p = fr.pt([
                l * 0.03 * a.cos() + rng.rnd(-1.0, 1.0) * l * 0.012,
                l * 0.03 * a.sin() + rng.rnd(-1.0, 1.0) * l * 0.012,
                tube_len * 0.97 + rng.rnd(-1.0, 1.0) * l * 0.04,
            ]);
            let c = [0.95 * rng.rnd(0.8, 1.0), 0.78 * rng.rnd(0.8, 1.0), 0.18];
            put(pts, p, c, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        }
    }

    // Five calyx spikes
    for k in 0..5 {
        let a = rot + k as f64 * TAU / 5.0;
        let p = fr.pt([l * 0.03 * a.cos(), l * 0.03 * a.sin(), l * 0.02]);
        let vd = fr.dir([a.cos() * 0.3, a.sin() * 0.3, 0.6]);
        let s = l * 0.2;
        let hv = [vd[0] * s, vd[1] * s, vd[2] * s];
        let seed = rng.rand();
        put(hair, p, pal.sepal, hv, seed, 0.0);
        put(hair, p, [0.7, 0.82, 0.5], hv, seed, 1.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn add_bud(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &JasminePalette,
    light: [f64; 3],
    cen: [f64; 3],
    axis: [f64; 3],
    l: f64,
) {
    let fr = Frame::new(cen, axis);
    for i in 0..1600 {
        let s = rng.rand();
        let th = rng.rnd(0.0, TAU);
        let rib = (5.0 * th + s * 2.5).cos();
        let rad = l
            * (0.035 + 0.05 * smooth(0.3, 0.8, s))
            * (1.0 - smooth(0.88, 1.0, s))
            * (1.0 + 0.12 * rib);
        let n = [th.cos(), th.sin(), 0.2 - s * 0.3];
        let mut c = if s < 0.2 {
            pal.sepal
        } else {
            mix3(pal.bud_d, pal.bud_l, smooth(0.4, 1.0, s))
        };
        c = mix3(c, [1.0, 0.9, 0.93], smooth(0.9, 1.0, s) * 0.7);
        if rib < -0.7 {
            c = mix3(c, pal.bud_d, 0.4);
        }
        let p = fr.pt([rad * th.cos(), rad * th.sin(), s * l]);
        let sc = shade(rng, light, c, fr.dir(norm(n)));
        put(pts, p, sc, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        if i % 14 == 0 {
            surf_samples.push(p);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_leaflet(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &JasminePalette,
    light: [f64; 3],
    p: [f64; 3],
    d_in: [f64; 3],
    len: f64,
    wid: f64,
) {
    let d = norm(d_in);
    let mut sv = cross(d, [0.0, 0.0, 1.0]);
    if hypot3(sv) < 1e-3 {
        sv = [1.0, 0.0, 0.0];
    }
    sv = norm(sv);
    let nv = cross(sv, d);
    let droop = rng.rnd(-0.15, 0.25);
    let fold = rng.rnd(0.2, 0.5);
    let pos = |u: f64, v: f64| -> [f64; 3] {
        let w = wid * (PI * clamp(u, 0.0, 1.0).powf(0.62)).sin().max(0.0).powf(0.85);
        let o = fold * w * v * v - droop * u * u * len * 0.4;
        [
            p[0] + d[0] * u * len + sv[0] * v * w + nv[0] * o,
            p[1] + d[1] * u * len + sv[1] * v * w + nv[1] * o,
            p[2] + d[2] * u * len + sv[2] * v * w + nv[2] * o,
        ]
    };
    add_surf(rng, pts, surf_samples, light, None, pos, 650, 0.9, |r, u, v| {
        let av = v.abs();
        let mut c = mix3(pal.leaf_d, pal.leaf_l, 0.2 + 0.5 * r.rand() * smooth(0.0, 1.0, u));
        if av < 0.07 {
            c = mix3(c, [0.55, 0.7, 0.35], 0.6);
        }
        c
    });
}

#[allow(clippy::too_many_arguments)]
fn add_compound(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &JasminePalette,
    light: [f64; 3],
    p: [f64; 3],
    d_in: [f64; 3],
    size: f64,
) {
    let d = norm(d_in);
    let mut sv = cross(d, [0.0, 0.0, 1.0]);
    if hypot3(sv) < 1e-3 {
        sv = [1.0, 0.0, 0.0];
    }
    sv = norm(sv);
    for _ in 0..120 {
        let q = add3(p, d, rng.rand() * size);
        put(pts, q, [0.2, 0.36, 0.14], [0.0, 0.0, 0.0], rng.rand(), 0.0);
    }
    for t in [0.32, 0.62] {
        for sg in [-1.0, 1.0] {
            let base = add3(p, d, t * size);
            let dd = norm(add3(
                add3(d, sv, sg * 0.85 / 0.55 * 0.55),
                [0.0, 0.0, rng.rnd(-0.1, 0.3)],
                1.0,
            ));
            add_leaflet(rng, pts, surf_samples, pal, light, base, dd, size * 0.42, size * 0.11);
        }
    }
    add_leaflet(
        rng,
        pts,
        surf_samples,
        pal,
        light,
        add3(p, d, size),
        d,
        size * 0.5,
        size * 0.13,
    );
}

#[inline]
fn bez(a: [f64; 3], c: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let m = 1.0 - t;
    [
        m * m * a[0] + 2.0 * m * t * c[0] + t * t * b[0],
        m * m * a[1] + 2.0 * m * t * c[1] + t * t * b[1],
        m * m * a[2] + 2.0 * m * t * c[2] + t * t * b[2],
    ]
}

#[inline]
fn bez_t(a: [f64; 3], c: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    norm([
        2.0 * (1.0 - t) * (c[0] - a[0]) + 2.0 * t * (b[0] - c[0]),
        2.0 * (1.0 - t) * (c[1] - a[1]) + 2.0 * t * (b[1] - c[1]),
        2.0 * (1.0 - t) * (c[2] - a[2]) + 2.0 * t * (b[2] - c[2]),
    ])
}

#[allow(clippy::too_many_arguments)]
fn add_stem(
    rng: &mut Rng,
    pts: &mut Vec<LilyVertex>,
    surf_samples: &mut Vec<[f64; 3]>,
    pal: &JasminePalette,
    light: [f64; 3],
    a: [f64; 3],
    c: [f64; 3],
    b: [f64; 3],
    rad: f64,
) {
    for i in 0..3200 {
        let t = rng.rand();
        let p = bez(a, c, b, t);
        let n = norm([rng.rnd(-1.0, 1.0), rng.rnd(-1.0, 1.0), rng.rnd(-1.0, 1.0)]);
        let q = add3(p, n, rad * (1.0 - 0.5 * t));
        let sc = shade(rng, light, pal.stem, n);
        put(pts, q, sc, [0.0, 0.0, 0.0], rng.rand(), 0.0);
        if i % 40 == 0 {
            surf_samples.push(q);
        }
    }
}

/// Builds the full deterministic jasmine vine scene matching Kenzamn/jasmine bit-for-bit.
pub fn build_jasmine(palette: usize) -> LilySceneData {
    let (scene, _s_end) = build_jasmine_with_rng_trace(palette);
    scene
}

pub(crate) fn build_jasmine_with_rng_trace(palette: usize) -> (LilySceneData, u32) {
    let pal = jasmine_palette(palette);
    let light = light_dir();
    let mut rng = Rng::new(20261207);

    let mut pts = Vec::with_capacity(173_100);
    let mut hair = Vec::with_capacity(2_050);
    let mut conn = Vec::with_capacity(12_000);
    let mut surf_samples: Vec<[f64; 3]> = Vec::with_capacity(16_000);

    let root = [0.05, -2.6, -0.3];
    let branches: [([f64; 3], [f64; 3], [f64; 3]); 5] = [
        (root, [-0.9, -1.1, -0.2], [-0.7, 0.4, 0.1]),
        (root, [0.9, -1.3, -0.1], [0.9, 0.0, 0.25]),
        ([-0.7, 0.4, 0.1], [-0.3, 1.1, 0.0], [0.3, 1.3, 0.1]),
        ([0.9, 0.0, 0.25], [1.3, 0.7, 0.0], [1.0, 1.45, 0.1]),
        ([-0.55, -1.25, 0.1], [-1.2, -1.0, 0.0], [-1.4, -0.4, 0.2]),
    ];

    for (bi, (a, c, b)) in branches.iter().copied().enumerate() {
        add_stem(
            &mut rng,
            &mut pts,
            &mut surf_samples,
            &pal,
            light,
            a,
            c,
            b,
            if bi < 2 { 0.034 } else { 0.024 },
        );
        for j in 0..6 {
            let t = 0.12 + j as f64 * 0.15;
            let p = bez(a, c, b, t);
            let tan = bez_t(a, c, b, t);
            let perp = norm(cross(tan, [0.0, 0.0, 1.0]));
            let sg = if j % 2 != 0 { 1.0 } else { -1.0 };
            let ld = norm([
                sg * perp[0] * 0.9 + tan[0] * 0.35,
                sg * perp[1] * 0.9 + tan[1] * 0.35,
                sg * perp[2] * 0.9 + tan[2] * 0.35 + 0.3,
            ]);
            let size = rng.rnd(0.5, 0.62);
            add_compound(&mut rng, &mut pts, &mut surf_samples, &pal, light, p, ld, size);
        }
    }

    let static_pts_count = pts.len();
    let static_hair_count = hair.len();
    let mut heads: Vec<FlowerHead> = Vec::with_capacity(8);

    // Three pink ribbed buds (pluckable heads)
    let buds: [([f64; 3], [f64; 3], f64); 3] = [
        ([-0.44, 0.78, 0.1], [-0.3, 1.0, 0.3], 0.55),
        ([1.0, 1.45, 0.1], [0.2, 1.0, 0.3], 0.6),
        ([-1.4, -0.4, 0.2], [-0.5, 0.8, 0.4], 0.6),
    ];
    for (c, a, l) in buds {
        let p0 = pts.len();
        let h0 = hair.len();
        add_bud(&mut rng, &mut pts, &mut surf_samples, &pal, light, c, a, l);
        let ax = norm(a);
        heads.push(FlowerHead {
            pivot: [c[0] as f32, c[1] as f32, c[2] as f32],
            hit_center: [
                (c[0] + ax[0] * l * 0.5) as f32,
                (c[1] + ax[1] * l * 0.5) as f32,
                (c[2] + ax[2] * l * 0.5) as f32,
            ],
            axis: [ax[0] as f32, ax[1] as f32, ax[2] as f32],
            radius: (l * 0.36) as f32,
            pts_start: p0,
            pts_count: pts.len() - p0,
            hair_start: h0,
            hair_count: hair.len() - h0,
        });
    }

    // Five star-shaped jasmine flowers (pluckable heads)
    let blossoms: [([f64; 3], [f64; 3], f64); 5] = [
        ([-0.7, 0.4, 0.1], [-0.4, 0.3, 1.0], 1.1),
        ([0.9, 0.0, 0.25], [0.35, 0.05, 1.0], 1.15),
        ([0.3, 1.3, 0.1], [0.15, 0.4, 1.0], 0.95),
        ([-0.55, -1.25, 0.1], [-0.3, -0.1, 1.0], 1.0),
        ([0.68, -1.3, 0.0], [0.4, -0.2, 1.0], 0.9),
    ];
    for (c, a, l) in blossoms {
        let p0 = pts.len();
        let h0 = hair.len();
        add_jasmine(&mut rng, &mut pts, &mut hair, &mut surf_samples, &pal, light, c, a, l);
        let ax = norm(a);
        heads.push(FlowerHead {
            pivot: [c[0] as f32, c[1] as f32, c[2] as f32],
            hit_center: [
                (c[0] + ax[0] * l * 0.78) as f32,
                (c[1] + ax[1] * l * 0.78) as f32,
                (c[2] + ax[2] * l * 0.78) as f32,
            ],
            axis: [ax[0] as f32, ax[1] as f32, ax[2] as f32],
            radius: (l * 0.58) as f32,
            pts_start: p0,
            pts_count: pts.len() - p0,
            hair_start: h0,
            hair_count: hair.len() - h0,
        });
    }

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
        while made < 6000 && guard < 200_000 {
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
