//! `GPU3D_Soft.cpp`, `GPU3D_Soft.h`: the 3D software rasterizer.
//!
//! ```text
//!   for each scanline
//!     for each polygon on it: edges ─► span ─► depth test ─► texture, blend ─► buffers
//!     final pass over the line above: edge marking, fog, antialiasing
//! ```
//!
//! It can run on a thread of its own, which lets the main thread know of each
//! finished scanline.

use std::{
    marker::PhantomPinned,
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread::JoinHandle,
};

use crate::{
    gpu3d::{Gpu3d, Polygon, Vertex},
    mem::{MemRegion, boxed_array},
    nds::NdsPtr,
};

// buffer dimensions are 258x194 to add a offscreen 1px border
// which simplifies edge marking tests
// buffer is duplicated to keep track of the two topmost pixels
// TODO: check if the hardware can accidentally plot pixels
// offscreen in that border
const SCANLINE_WIDTH: usize = 258;
const NUM_SCANLINES: usize = 194;
const BUFFER_SIZE: usize = SCANLINE_WIDTH * NUM_SCANLINES;
const FIRST_PIXEL_OFFSET: usize = SCANLINE_WIDTH + 1;

type Buffer = Box<[u32; BUFFER_SIZE * 2]>;

// bits of DISP3DCNT
const DISP_TEXTURE: u32 = 1 << 0;
const DISP_HIGHLIGHT: u32 = 1 << 1;
const DISP_BLEND: u32 = 1 << 3;
const DISP_ANTIALIAS: u32 = 1 << 4;
const DISP_EDGE_MARKING: u32 = 1 << 5;
const DISP_FOG_ALPHA_ONLY: u32 = 1 << 6;
const DISP_FOG: u32 = 1 << 7;
const DISP_CLEAR_IMAGE: u32 = 1 << 14;

// attribute buffer:
// bit0-3: edge flags (left/right/top/bottom)
// bit4: backfacing flag
// bit8-12: antialiasing alpha
// bit15: fog enable
// bit16-21: polygon ID for translucent pixels
// bit22: translucent flag
// bit24-29: polygon ID for opaque pixels
const ATTR_EDGES: u32 = 0xF;
const ATTR_BACK_FACING: u32 = 1 << 4;
const ATTR_FOG: u32 = 1 << 15;
const ATTR_TRANSLUCENT: u32 = 1 << 22;

/// Set in an edge's coverage if it changes along the scanline.
const COVERAGE_X_MAJOR: u32 = 1 << 31;

/// The address of a pixel in the buffers.
#[inline(always)]
const fn pixel_addr(x: i32, y: i32) -> usize {
    (y as usize)
        .wrapping_mul(SCANLINE_WIDTH)
        .wrapping_add(FIRST_PIXEL_OFFSET)
        .wrapping_add(x as usize)
}

/// `num * factor / den`, widened; 0 for a zero divisor.
#[inline(always)]
fn scale(num: i32, factor: i32, den: i32) -> i32 {
    let product = i64::from(num).wrapping_mul(factor.into());
    product.checked_div(den.into()).unwrap_or(0) as i32
}

// Notes on the interpolator:
//
// This is a theory on how the DS hardware interpolates values. It matches hardware output
// in the tests I did, but the hardware may be doing it differently. You never know.
//
// Assuming you want to perspective-correctly interpolate a variable named A across two points
// in a typical rasterizer, you would calculate A/W and 1/W at each point, interpolate linearly,
// then divide A/W by 1/W to recover the correct A value.
//
// The DS GPU approximates interpolation by calculating a perspective-correct interpolation
// between 0 and 1, then using the result as a factor to linearly interpolate the actual
// vertex attributes. The factor has 9 bits of precision when interpolating along Y and
// 8 bits along X.
//
// There's a special path for when the two W values are equal: it directly does linear
// interpolation, avoiding precision loss from the aforementioned approximation.
// Which is desirable when using the GPU to draw 2D graphics.
#[derive(Clone, Copy, Default)]
struct Interpolator<const ALONG_Y: bool> {
    x0: i32,
    xdiff: i32,
    x: i32,

    linear: bool,
    wbuffer: bool,

    xrecip_z: i32,
    w0n: i32,
    w0d: i32,
    w1d: i32,

    yfactor: u32,
}

impl<const ALONG_Y: bool> Interpolator<ALONG_Y> {
    const SHIFT: u32 = if ALONG_Y { 9 } else { 8 };

    #[inline(always)]
    fn new(x0: i32, x1: i32, w0: i32, w1: i32, wbuffer: bool) -> Self {
        let xdiff = x1.wrapping_sub(x0);

        // linear mode is used if both W values are equal and have
        // low-order bits cleared (0-6 along X, 1-6 along Y)
        let mask = if ALONG_Y { 0x7E } else { 0x7F };
        let linear = w0 == w1 && w0 & mask == 0;

        let (w0n, w0d, w1d) = if ALONG_Y {
            (w0 >> 1, w0.wrapping_add(w0 & !w1 & 1) >> 1, w1 >> 1)
        } else {
            (w0, w0, w1)
        };

        Self {
            x0,
            xdiff,
            x: 0,
            linear,
            wbuffer,
            // calculate reciprocal for Z interpolation
            // TODO eventually: use a faster reciprocal function?
            xrecip_z: (1_i32 << 22).checked_div(xdiff).unwrap_or(0),
            w0n,
            w0d,
            w1d,
            yfactor: 0,
        }
    }

    #[inline(always)]
    fn set_x(&mut self, x: i32) {
        let x = x.wrapping_sub(self.x0);
        self.x = x;
        if self.xdiff != 0 && (!self.linear || self.wbuffer) {
            let num = x.wrapping_mul(self.w0n).wrapping_shl(Self::SHIFT).cast_unsigned();
            let den = x
                .wrapping_mul(self.w0d)
                .wrapping_add(self.xdiff.wrapping_sub(x).wrapping_mul(self.w1d))
                .cast_unsigned();

            // this seems to be a proper division on hardware :/
            // I haven't been able to find cases that produce imperfect output
            self.yfactor = num.checked_div(den).unwrap_or(0);
        }
    }

    /// The perspective-correct factor, from the other end.
    #[inline(always)]
    const fn inverse_factor(&self) -> u32 {
        1_u32.wrapping_shl(Self::SHIFT).wrapping_sub(self.yfactor)
    }

    #[inline(always)]
    fn interpolate(&self, y0: i32, y1: i32) -> i32 {
        if self.xdiff == 0 || y0 == y1 {
            return y0;
        }

        // from the lower value to the higher
        let (base, diff) =
            if y0 < y1 { (y0, y1.wrapping_sub(y0)) } else { (y1, y0.wrapping_sub(y1)) };

        if self.linear {
            // linear interpolation
            let x = if y0 < y1 { self.x } else { self.xdiff.wrapping_sub(self.x) };
            base.wrapping_add(scale(diff, x, self.xdiff))
        } else {
            // perspective-correct approx. interpolation
            let factor = if y0 < y1 { self.yfactor } else { self.inverse_factor() };
            let offset = diff.cast_unsigned().wrapping_mul(factor).wrapping_shr(Self::SHIFT);
            base.wrapping_add_unsigned(offset)
        }
    }

    #[inline(always)]
    fn interpolate_z(&self, z0: i32, z1: i32) -> i32 {
        if self.xdiff == 0 || z0 == z1 {
            return z0;
        }

        let (base, mut disp) =
            if z0 < z1 { (z0, z1.wrapping_sub(z0)) } else { (z1, z0.wrapping_sub(z1)) };

        if self.wbuffer {
            // W-buffering: perspective-correct approx. interpolation
            let factor = if z0 < z1 { self.yfactor } else { self.inverse_factor() };
            let offset = i64::from(disp).wrapping_mul(factor.into()).wrapping_shr(Self::SHIFT);
            return base.wrapping_add(offset as i32);
        }

        // Z-buffering: linear interpolation
        // still doesn't quite match hardware...
        let factor = if z0 < z1 { self.x } else { self.xdiff.wrapping_sub(self.x) };
        let product = |disp: i32| {
            i64::from(disp).wrapping_mul(factor.into()).wrapping_mul(self.xrecip_z.into())
        };

        if ALONG_Y {
            let mut shift = 0_u32;
            while disp > 0x3FF {
                disp >>= 1;
                shift = shift.wrapping_add(1);
            }
            base.wrapping_add((product(disp) >> 22).wrapping_shl(shift) as i32)
        } else {
            base.wrapping_add((product(disp >> 9) >> 13) as i32)
        }
    }
}

/// An edge of a polygon.
#[derive(Clone, Copy, Default)]
struct Slope<const RIGHT: bool> {
    increment: i32,
    negative: bool,
    x_major: bool,
    interp: Interpolator<true>,

    x0: i32,
    xmin: i32,
    xmax: i32,
    xlen: i32,
    ylen: i32,
    dx: i32,
    y: i32,

    xcov_incr: i32,
}

impl<const RIGHT: bool> Slope<RIGHT> {
    fn dummy(x0: i32, wbuffer: bool) -> Self {
        let mut interp = Interpolator::new(0, 0, 0, 0, wbuffer);
        interp.set_x(0);
        Self { x0, xmin: x0, xmax: x0, interp, ..Self::default() }
    }

    fn new((x0, y0, w0): (i32, i32, i32), (x1, y1, w1): (i32, i32, i32), y: i32, wb: bool) -> Self {
        let negative = x1 < x0;
        let (xmin, xmax) = match x1.cmp(&x0) {
            std::cmp::Ordering::Greater => (x0, x1.wrapping_sub(1)),
            std::cmp::Ordering::Less => (x1, x0.wrapping_sub(1)),
            std::cmp::Ordering::Equal => (x0, x0),
        };

        let xlen = xmax.wrapping_add(1).wrapping_sub(xmin);
        let ylen = y1.wrapping_sub(y0);

        // slope increment has a 18-bit fractional part
        // note: for some reason, x/y isn't calculated directly,
        // instead, 1/y is calculated and then multiplied by x
        // TODO: this is still not perfect (see for example x=169 y=33)
        let increment = if ylen == xlen && xlen != 1 {
            0x4_0000
        } else {
            let yrecip = (1_i32 << 18).checked_div(ylen).unwrap_or(0);
            x1.wrapping_sub(x0).wrapping_mul(yrecip).wrapping_abs()
        };

        let x_major = increment > 0x4_0000;

        let start = if x_major {
            match (RIGHT, negative) {
                (true, true) => 0x2_0000 + 0x4_0000,
                (true, false) => increment.wrapping_sub(0x2_0000),
                (false, true) => increment.wrapping_sub(0x2_0000).wrapping_add(0x4_0000),
                (false, false) => 0x2_0000,
            }
        } else if increment != 0 && negative {
            0x4_0000
        } else {
            0
        };
        let dx = start.wrapping_add(y.wrapping_sub(y0).wrapping_mul(increment));

        let interpoffset = i32::from(increment >= 0x4_0000 && (RIGHT ^ negative));
        let mut interp = Interpolator::new(
            y0.wrapping_sub(interpoffset),
            y1.wrapping_sub(interpoffset),
            w0,
            w1,
            wb,
        );
        interp.set_x(y);

        // used for calculating AA coverage
        let xcov_incr = if x_major { (ylen << 10).checked_div(xlen).unwrap_or(0) } else { 0 };

        Self { increment, negative, x_major, interp, x0, xmin, xmax, xlen, ylen, dx, y, xcov_incr }
    }

    fn step(&mut self) -> i32 {
        self.dx = self.dx.wrapping_add(self.increment);
        self.y = self.y.wrapping_add(1);
        self.interp.set_x(self.y);
        self.x_val()
    }

    const fn x_val(&self) -> i32 {
        let offset = self.dx >> 18;
        let ret =
            if self.negative { self.x0.wrapping_sub(offset) } else { self.x0.wrapping_add(offset) };

        if ret < self.xmin {
            self.xmin
        } else if ret > self.xmax {
            self.xmax
        } else {
            ret
        }
    }

    fn edge_params_x_major<const SWAPPED: bool>(&self) -> (i32, u32) {
        let startx = self.dx >> 18;

        // only do length calc for right side when swapped as it's
        // only needed for aa calcs, as actual line spans are broken
        let length = if RIGHT ^ self.negative {
            startx.wrapping_sub(self.dx.wrapping_sub(self.increment) >> 18)
        } else {
            (self.dx.wrapping_add(self.increment) >> 18).wrapping_sub(startx)
        };

        // for X-major edges, we return the coverage
        // for the first pixel, and the increment for
        // further pixels on the same scanline
        let startx = if self.negative { self.xlen.wrapping_sub(startx) } else { startx };
        let startx = if RIGHT { startx.wrapping_sub(length).wrapping_add(1) } else { startx };

        let startcov = (startx << 10)
            .wrapping_add(0x1FF)
            .wrapping_mul(self.ylen)
            .checked_div(self.xlen)
            .unwrap_or(0);
        let coverage = COVERAGE_X_MAJOR
            | ((startcov & 0x3FF) << 12).cast_unsigned()
            | (self.xcov_incr & 0x3FF).cast_unsigned();

        (if SWAPPED { 1 } else { length }, coverage)
    }

    const fn edge_params_y_major<const SWAPPED: bool>(&self) -> (i32, u32) {
        if self.increment == 0 {
            // for some reason vertical edges' aa values
            // are inverted too when the edges are swapped
            return (1, if SWAPPED { 0 } else { 31 });
        }

        let mut cov = (self.dx >> 9).wrapping_add(self.increment >> 10) >> 4;
        if cov >> 5 != self.dx >> 18 {
            cov = 31;
        }
        cov &= 0x1F;
        if RIGHT ^ self.negative == SWAPPED {
            cov ^= 0x1F;
        }
        (1, cov.cast_unsigned())
    }

    /// Length and coverage.
    fn edge_params<const SWAPPED: bool>(&self) -> (i32, u32) {
        if self.x_major {
            self.edge_params_x_major::<SWAPPED>()
        } else {
            self.edge_params_y_major::<SWAPPED>()
        }
    }

    /// Whether its pixels are drawn without antialiasing, if next to the flat
    /// bottom of the polygon.
    const fn fills_bottom(&self, at_bottom: bool) -> bool {
        at_bottom && self.x_major
    }
}

#[derive(Clone, Copy)]
struct RendererPolygon {
    /// Index into the polygon RAM.
    index: u32,

    slope_l: Slope<false>,
    slope_r: Slope<true>,
    xl: i32,
    xr: i32,
    // vertices of the polygon
    cur_vl: usize,
    cur_vr: usize,
    next_vl: usize,
    next_vr: usize,
}

const fn next_vertex(polygon: &Polygon, vertex: usize, forward: bool) -> usize {
    let nverts = polygon.num_vertices as usize;
    if forward {
        let next = vertex.wrapping_add(1);
        if next >= nverts { 0 } else { next }
    } else if vertex == 0 {
        nverts.wrapping_sub(1)
    } else {
        vertex.wrapping_sub(1)
    }
}

/// Moves on to the edge that is at `y`.
fn advance_edge(
    (gpu3d, polygon): (&Gpu3d, &Polygon),
    (cur, next): (&mut usize, &mut usize),
    y: i32,
    forward: bool,
) {
    while y >= final_position(gpu3d, polygon, *next)[1] && *cur != polygon.v_bottom as usize {
        *cur = *next;
        *next = next_vertex(polygon, *cur, forward);
    }
}

fn vertex<'a>(gpu3d: &'a Gpu3d, polygon: &Polygon, index: usize) -> &'a Vertex {
    &gpu3d.vertex_ram[polygon.vertices[index] as usize]
}

fn final_position(gpu3d: &Gpu3d, polygon: &Polygon, index: usize) -> [i32; 2] {
    vertex(gpu3d, polygon, index).final_position
}

impl RendererPolygon {
    fn new(gpu3d: &Gpu3d, index: u32) -> Self {
        let polygon = &gpu3d.polygon_ram[index as usize];
        let top = polygon.v_top as usize;

        let mut rp = Self {
            index,
            slope_l: Slope::default(),
            slope_r: Slope::default(),
            xl: 0,
            xr: 0,
            cur_vl: top,
            cur_vr: top,
            next_vl: next_vertex(polygon, top, polygon.facing_view),
            next_vr: next_vertex(polygon, top, !polygon.facing_view),
        };

        if polygon.y_bottom == polygon.y_top {
            let x = |i: usize| final_position(gpu3d, polygon, i)[0];
            let (mut left, mut right) = (0, 0);
            for i in [1, (polygon.num_vertices as usize).wrapping_sub(1)] {
                if x(i) < x(left) {
                    left = i;
                }
                if x(i) > x(right) {
                    right = i;
                }
            }

            (rp.cur_vl, rp.next_vl) = (left, left);
            (rp.cur_vr, rp.next_vr) = (right, right);

            rp.xl = x(left);
            rp.xr = x(right);
            rp.slope_l = Slope::dummy(rp.xl, polygon.w_buffer);
            rp.slope_r = Slope::dummy(rp.xr, polygon.w_buffer);
        } else {
            rp.setup_left_edge(gpu3d, polygon, polygon.y_top);
            rp.setup_right_edge(gpu3d, polygon, polygon.y_top);
        }
        rp
    }

    fn setup_left_edge(&mut self, gpu3d: &Gpu3d, polygon: &Polygon, y: i32) {
        let edge = (&mut self.cur_vl, &mut self.next_vl);
        advance_edge((gpu3d, polygon), edge, y, polygon.facing_view);
        self.slope_l = Self::slope(gpu3d, polygon, self.cur_vl, self.next_vl, y);
        self.xl = self.slope_l.x_val();
    }

    fn setup_right_edge(&mut self, gpu3d: &Gpu3d, polygon: &Polygon, y: i32) {
        let edge = (&mut self.cur_vr, &mut self.next_vr);
        advance_edge((gpu3d, polygon), edge, y, !polygon.facing_view);
        self.slope_r = Self::slope(gpu3d, polygon, self.cur_vr, self.next_vr, y);
        self.xr = self.slope_r.x_val();
    }

    fn slope<const RIGHT: bool>(
        gpu3d: &Gpu3d,
        polygon: &Polygon,
        from: usize,
        to: usize,
        y: i32,
    ) -> Slope<RIGHT> {
        let end = |i: usize| {
            let [x, y] = final_position(gpu3d, polygon, i);
            (x, y, polygon.final_w[i])
        };
        Slope::new(end(from), end(to), y, polygon.w_buffer)
    }

    /// Sets up the next edges if those so far end above `y`.
    fn update_edges(&mut self, gpu3d: &Gpu3d, polygon: &Polygon, y: i32) {
        if polygon.y_top == polygon.y_bottom {
            return;
        }
        let bottom = polygon.v_bottom as usize;
        if y >= final_position(gpu3d, polygon, self.next_vl)[1] && self.cur_vl != bottom {
            self.setup_left_edge(gpu3d, polygon, y);
        }
        if y >= final_position(gpu3d, polygon, self.next_vr)[1] && self.cur_vr != bottom {
            self.setup_right_edge(gpu3d, polygon, y);
        }
    }

    fn step(&mut self) {
        self.xl = self.slope_l.step();
        self.xr = self.slope_r.step();
    }
}

/// One end of a [`Span`].
struct SpanEnd<'a> {
    /// The ends of its edge, and where it is between them.
    cur: &'a Vertex,
    next: &'a Vertex,
    interp: Interpolator<true>,
    w: i32,
    z: i32,

    fill: bool,
    /// In pixels.
    length: i32,
    coverage: u32,
}

/// A scanline of a polygon.
struct Span<'a> {
    xstart: i32,
    xend: i32,
    left: SpanEnd<'a>,
    right: SpanEnd<'a>,
}

impl<'a> Span<'a> {
    fn new(gpu3d: &'a Gpu3d, polygon: &Polygon, rp: &RendererPolygon, y: i32) -> Self {
        let (slope_l, slope_r) = (&rp.slope_l, &rp.slope_r);

        let end = |cur: usize, next: usize, interp: Interpolator<true>| SpanEnd {
            cur: vertex(gpu3d, polygon, cur),
            next: vertex(gpu3d, polygon, next),
            interp,
            w: interp.interpolate(polygon.final_w[cur], polygon.final_w[next]),
            z: interp.interpolate_z(polygon.final_z[cur], polygon.final_z[next]),
            fill: true,
            length: 0,
            coverage: 0,
        };
        let mut left = end(rp.cur_vl, rp.next_vl, slope_l.interp);
        let mut right = end(rp.cur_vr, rp.next_vr, slope_r.interp);

        let (mut xstart, mut xend) = (rp.xl, rp.xr);

        // right vertical edges are pushed 1px to the left as long as either:
        // the left edge slope is not 0, or the span is not 0 pixels wide, and it is not at the leftmost pixel of the screen
        if slope_r.increment == 0 && (slope_l.increment != 0 || xstart != xend) && xend != 0 {
            xend = xend.wrapping_sub(1);
        }

        // edges are always filled if antialiasing/edgemarking are enabled,
        // if the pixels are translucent and alpha blending is enabled, or if the polygon is wireframe
        let polyalpha = (polygon.attr >> 16) & 0x1F;
        let always_filled = gpu3d.render_disp_cnt & (DISP_ANTIALIAS | DISP_EDGE_MARKING) != 0
            || (polyalpha < 31 && gpu3d.render_disp_cnt & DISP_BLEND != 0)
            || polyalpha == 0;

        // next to a flat bottom edge
        let at_bottom = y == polygon.y_bottom.wrapping_sub(1)
            && left.next.final_position[0] != right.next.final_position[0];

        // if the left and right edges are swapped, render backwards.
        // on hardware, swapped edges seem to break edge length calculation,
        // causing X-major edges to be rendered wrong when filled,
        // and resulting in buggy looking anti-aliasing on X-major edges
        if xstart > xend {
            std::mem::swap(&mut left, &mut right);
            std::mem::swap(&mut xstart, &mut xend);

            (left.length, left.coverage) = slope_r.edge_params::<true>();
            (right.length, right.coverage) = slope_l.edge_params::<true>();

            // edge fill rules for swapped opaque edges:
            // * right edge is filled if slope > 1, or if the left edge = 0, but is never filled if it is < -1
            // * left edge is filled if slope <= 1
            // * the bottom-most pixel of negative x-major slopes are filled if they are next to a flat bottom edge
            // checkme: do swapped line polygons exist?
            if !always_filled {
                left.fill = slope_r.negative || !slope_r.x_major || slope_r.fills_bottom(at_bottom);
                right.fill = (!slope_l.negative && slope_l.x_major)
                    || (!(slope_l.negative && slope_l.x_major) && slope_r.increment == 0)
                    || slope_l.fills_bottom(at_bottom);
            }
        } else {
            (left.length, left.coverage) = slope_l.edge_params::<false>();
            (right.length, right.coverage) = slope_r.edge_params::<false>();

            // edge fill rules for unswapped opaque edges:
            // * right edge is filled if slope > 1
            // * left edge is filled if slope <= 1
            // * edges with slope = 0 are always filled
            // * the bottom-most pixel of negative x-major slopes are filled if they are next to a flat bottom edge
            // * edges are filled if both sides are identical and fully overlapping
            if !always_filled {
                left.fill = slope_l.negative
                    || !slope_l.x_major
                    || slope_l.fills_bottom(at_bottom)
                    || (slope_l.increment == slope_r.increment
                        && xstart.wrapping_add(left.length) == xend.wrapping_add(1));
                right.fill = (!slope_r.negative && slope_r.x_major)
                    || slope_r.increment == 0
                    || slope_r.fills_bottom(at_bottom);
            }
        }

        Self { xstart, xend, left, right }
    }

    /// Calls `draw(x, edge flags, coverage)` for each pixel to fill.
    /// `draw` returns whether the coverage moves on.
    #[inline(always)]
    fn for_each_pixel(
        &self,
        polygon: &Polygon,
        y: i32,
        mut draw: impl FnMut(i32, u32, u32) -> bool,
    ) {
        let yedge = if y == polygon.y_top {
            0x4
        } else if y == polygon.y_bottom.wrapping_sub(1) {
            0x8
        } else {
            0
        };
        let wireframe = (polygon.attr >> 16) & 0x1F == 0;

        let end = self.xend.wrapping_add(1);
        let mut x = self.xstart.max(0);

        // the coverage of an edge's first pixel, and what it grows by
        let coverage = |edge: &SpanEnd| {
            if edge.coverage & COVERAGE_X_MAJOR == 0 {
                return (None, 0);
            }
            let xcov = (edge.coverage >> 12) & 0x3FF;
            (Some(if xcov == 0x3FF { 0 } else { xcov }), edge.coverage & 0x3FF)
        };

        // part 1: left edge
        let xlimit = self.xstart.wrapping_add(self.left.length).min(end).min(256);
        if self.left.fill {
            let (mut xcov, step) = coverage(&self.left);
            while x < xlimit {
                let cov = xcov.map_or(self.left.coverage, |xcov: u32| (xcov >> 5).min(31));
                if draw(x, yedge | 0x1, cov) {
                    xcov = xcov.map(|xcov| xcov.wrapping_add(step));
                }
                x = x.wrapping_add(1);
            }
        } else {
            x = xlimit;
        }

        // part 2: polygon inside
        let xlimit = end.wrapping_sub(self.right.length).min(end).min(256);
        if wireframe && yedge == 0 {
            x = x.max(xlimit);
        } else {
            while x < xlimit {
                // set coverage to avoid black lines from anti-aliasing
                draw(x, yedge, 0x1F);
                x = x.wrapping_add(1);
            }
        }

        // part 3: right edge
        let xlimit = end.min(256);
        if self.right.fill {
            let (mut xcov, step) = coverage(&self.right);
            while x < xlimit {
                let cov = xcov
                    .map_or(self.right.coverage, |xcov: u32| 0x1F_u32.saturating_sub(xcov >> 5));
                if draw(x, yedge | 0x2, cov) {
                    xcov = xcov.map(|xcov| xcov.wrapping_add(step));
                }
                x = x.wrapping_add(1);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum DepthTest {
    EqualZ,
    EqualW,
    LessThan,
    LessThanFrontFacing,
}

impl DepthTest {
    const fn new(polygon: &Polygon) -> Self {
        match (polygon.attr & (1 << 14) != 0, polygon.w_buffer, polygon.facing_view) {
            (true, true, _) => Self::EqualW,
            (true, false, _) => Self::EqualZ,
            (false, _, true) => Self::LessThanFrontFacing,
            (false, _, false) => Self::LessThan,
        }
    }

    // depth test is 'less or equal' instead of 'less than' under the following conditions:
    // * when drawing a front-facing pixel over an opaque back-facing pixel
    // * when drawing wireframe edges, under certain conditions (TODO)
    //
    // range is different based on depth-buffering mode
    // Z-buffering: +-0x200
    // W-buffering: +-0xFF
    #[inline(always)]
    const fn passes(self, dstz: u32, z: i32, dstattr: u32) -> bool {
        let dstz = dstz.cast_signed();
        let diff = dstz.wrapping_sub(z);
        match self {
            Self::EqualZ => diff.wrapping_add(0x200).cast_unsigned() <= 0x400,
            Self::EqualW => diff.wrapping_add(0xFF).cast_unsigned() <= 0x1FE,
            // opaque, back facing
            Self::LessThanFrontFacing
                if dstattr & (ATTR_TRANSLUCENT | ATTR_BACK_FACING) == ATTR_BACK_FACING =>
            {
                z <= dstz
            }
            Self::LessThan | Self::LessThanFrontFacing => z < dstz,
        }
    }
}

// ---- Colors ---------------------------------

/// The components of a 15-bit color, extended to 6 bits.
#[inline(always)]
const fn unpack_rgb5(color: u32) -> [u32; 3] {
    const fn extend(val: u32) -> u32 {
        let val = val & 0x3E;
        if val != 0 { val | 1 } else { 0 }
    }
    [extend(color << 1), extend(color >> 4), extend(color >> 9)]
}

/// The components of a pixel: R, G, B, 6 bits each.
#[inline(always)]
const fn unpack_rgb6(color: u32) -> [u32; 3] {
    [color & 0x3F, (color >> 8) & 0x3F, (color >> 16) & 0x3F]
}

#[inline(always)]
const fn pack([r, g, b]: [u32; 3], a: u32) -> u32 {
    r | (g << 8) | (b << 16) | (a << 24)
}

/// `(a * weight + b * (total - weight)) / total`, where `total` is `1 << shift`.
#[inline(always)]
const fn mix(a: u32, b: u32, weight: u32, shift: u32) -> u32 {
    let other = 1_u32.wrapping_shl(shift).wrapping_sub(weight);
    a.wrapping_mul(weight).wrapping_add(b.wrapping_mul(other)).wrapping_shr(shift)
}

#[inline(always)]
const fn mix_rgb(a: [u32; 3], b: [u32; 3], weight: u32, shift: u32) -> [u32; 3] {
    [mix(a[0], b[0], weight, shift), mix(a[1], b[1], weight, shift), mix(a[2], b[2], weight, shift)]
}

/// Mixes 15-bit colors, `weight` eighths of the first.
const fn mix_rgb5(a: u16, b: u16, weight: u32) -> u16 {
    const fn component(a: u16, b: u16, mask: u16, weight: u32) -> u16 {
        mix((a & mask) as u32, (b & mask) as u32, weight, 3) as u16 & mask
    }
    component(a, b, 0x001F, weight)
        | component(a, b, 0x03E0, weight)
        | component(a, b, 0x7C00, weight)
}

/// Wraps, mirrors or clamps a texture coordinate.
#[inline(always)]
const fn wrap_tex_coord(coord: i16, size: i32, repeat: bool, flip: bool) -> i32 {
    let coord = (coord >> 4) as i32;
    let max = size.wrapping_sub(1);
    if !repeat {
        if coord < 0 {
            0
        } else if coord > max {
            max
        } else {
            coord
        }
    } else if flip && coord & size != 0 {
        max.wrapping_sub(coord & max)
    } else {
        coord & max
    }
}

/// The rasterizer's memory, and what it renders from.
struct Rasterizer {
    nds: NdsPtr,
    texture: MemRegion,
    tex_pal: MemRegion,

    color_buffer: Buffer,
    depth_buffer: Buffer,
    attr_buffer: Buffer,

    /// Of this scanline and the one before.
    stencil_buffer: [[u8; 256]; 2],
    prev_is_shadow_mask: bool,

    polygon_list: Vec<RendererPolygon>,

    /// The main thread reads finished scanlines while this one is at work.
    _pin: PhantomPinned,
}

impl Rasterizer {
    /// Color and alpha.
    fn texture_lookup(&self, texparam: u32, texpal: u32, s: i16, t: i16) -> (u16, u32) {
        let width = 8_i32.wrapping_shl((texparam >> 20) & 0x7);
        let height = 8_i32.wrapping_shl((texparam >> 23) & 0x7);

        // texture wrapping
        // TODO: optimize this somehow
        // testing shows that it's hardly worth optimizing, actually
        let s =
            wrap_tex_coord(s, width, texparam & (1 << 16) != 0, texparam & (1 << 18) != 0) as u32;
        let t =
            wrap_tex_coord(t, height, texparam & (1 << 17) != 0, texparam & (1 << 19) != 0) as u32;
        let width = width.cast_unsigned();

        let texel = t.wrapping_mul(width).wrapping_add(s);
        let addr = (texparam & 0xFFFF) << 3;
        let read = |offset: u32| unsafe { self.texture.read::<u8>(addr.wrapping_add(offset)) };
        let color = |pal: u32, index: u8| unsafe {
            self.tex_pal.read::<u16>(pal.wrapping_add(u32::from(index) << 1))
        };
        // of a paletted format where color 0 may be transparent
        let opaque = |pal: u32, index: u8| {
            let transparent = index == 0 && texparam & (1 << 29) != 0;
            (color(pal, index), if transparent { 0 } else { 31 })
        };
        let pal = texpal << 4;

        match (texparam >> 26) & 0x7 {
            1 => {
                // A3I5
                let pixel = read(texel);
                let alpha = u32::from(pixel >> 5);
                (color(pal, pixel & 0x1F), (alpha << 2) | (alpha >> 1))
            }
            2 => {
                // 4-color
                let pixel = read(texel >> 2).wrapping_shr((s & 0x3) << 1) & 0x3;
                opaque(texpal << 3, pixel)
            }
            3 => {
                // 16-color
                let pixel = read(texel >> 1);
                opaque(pal, if s & 0x1 != 0 { pixel >> 4 } else { pixel & 0xF })
            }
            // 256-color
            4 => opaque(pal, read(texel)),
            5 => self.compressed_texture_lookup(addr, pal, width, s, t),
            6 => {
                // A5I3
                let pixel = read(texel);
                (color(pal, pixel & 0x7), u32::from(pixel >> 3))
            }
            7 => {
                // direct color
                let color: u16 = unsafe { self.texture.read(addr.wrapping_add(texel << 1)) };
                (color, if color & 0x8000 != 0 { 31 } else { 0 })
            }
            _ => (0, 0),
        }
    }

    fn compressed_texture_lookup(
        &self,
        addr: u32,
        pal: u32,
        width: u32,
        s: u32,
        t: u32,
    ) -> (u16, u32) {
        let block = (t & 0x3FC).wrapping_mul(width >> 2).wrapping_add(s & 0x3FC);
        // address used for all calcs wraps around after slot 3
        let addr = addr.wrapping_add(block).wrapping_add(t & 0x3) & 0x7_FFFF;

        let slot1addr = 0x2_0000_u32
            .wrapping_add((addr & 0x1_FFFC) >> 1)
            .wrapping_add(if addr >= 0x4_0000 { 0x1_0000 } else { 0 });

        // reading slot 1 for texels should always read 0
        let val = if (0x2_0000..0x4_0000).contains(&addr) {
            0
        } else {
            unsafe { self.texture.read::<u8>(addr) }.wrapping_shr((s & 0x3) << 1) & 0x3
        };

        let palinfo: u16 = unsafe { self.texture.read(slot1addr) };
        let pal = pal.wrapping_add(u32::from(palinfo & 0x3FFF) << 2);
        let color = |index: u32| unsafe { self.tex_pal.read::<u16>(pal.wrapping_add(index << 1)) };

        let color = match (val, palinfo >> 14) {
            (2, 1) => mix_rgb5(color(0), color(1), 4),
            (2, 3) => mix_rgb5(color(0), color(1), 5),
            (3, 3) => mix_rgb5(color(0), color(1), 3),
            (3, 0 | 1) => return (0, 0),
            _ => color(val.into()),
        };
        (color, 31)
    }

    fn alpha_blend(&self, srccolor: u32, dstcolor: u32, alpha: u32) -> u32 {
        let dstalpha = dstcolor >> 24;

        if dstalpha == 0 {
            return srccolor;
        }

        let mut src = unpack_rgb6(srccolor);
        if self.nds.gpu.gpu3d.render_disp_cnt & DISP_BLEND != 0 {
            src = mix_rgb(src, unpack_rgb6(dstcolor), alpha.wrapping_add(1), 5);
        }

        pack(src, dstalpha.max(alpha))
    }

    #[inline(always)]
    fn render_pixel(&self, polygon: &Polygon, vertex_color: [u32; 3], s: i16, t: i16) -> u32 {
        let gpu3d = &self.nds.gpu.gpu3d;
        let mut v = vertex_color;

        let blendmode = (polygon.attr >> 4) & 0x3;
        let polyalpha = (polygon.attr >> 16) & 0x1F;

        let toon_color =
            || unpack_rgb5(gpu3d.render_toon_table[((v[0] >> 1) & 0x1F) as usize].into());
        let highlight = blendmode == 2 && gpu3d.render_disp_cnt & DISP_HIGHLIGHT != 0;

        // highlight mode: color is calculated normally
        // except all vertex color components are set
        // to the red component
        // the toon color is added to the final color
        let added = if highlight { toon_color() } else { [0; 3] };
        if highlight {
            v = [v[0]; 3];
        } else if blendmode == 2 {
            // toon mode: vertex color is replaced by toon color
            v = toon_color();
        }

        let (mut color, mut a) = (v, polyalpha);
        if gpu3d.render_disp_cnt & DISP_TEXTURE != 0 && (polygon.tex_param >> 26) & 0x7 != 0 {
            let (tcolor, talpha) =
                self.texture_lookup(polygon.tex_param, polygon.tex_palette, s, t);
            let tex = unpack_rgb5(tcolor.into());

            if blendmode & 0x1 != 0 {
                // decal
                color = match talpha {
                    0 => v,
                    31 => tex,
                    _ => [0, 1, 2].map(|i| {
                        let vertex = v[i].wrapping_mul(31_u32.wrapping_sub(talpha));
                        tex[i].wrapping_mul(talpha).wrapping_add(vertex) >> 5
                    }),
                };
            } else {
                // modulate
                let modulate = |a: u32, b: u32| {
                    a.wrapping_add(1).wrapping_mul(b.wrapping_add(1)).wrapping_sub(1)
                };
                color = [0, 1, 2].map(|i| modulate(tex[i], v[i]) >> 6);
                a = modulate(talpha, polyalpha) >> 5;
            }
        }

        if highlight {
            color = [0, 1, 2].map(|i| color[i].wrapping_add(added[i]).min(63));
        }

        // checkme: can wireframe polygons use texture alpha?
        if polyalpha == 0 {
            a = 31;
        }

        pack(color, a)
    }

    /// `z` is `None` if it is not to be updated.
    fn plot_translucent_pixel(
        &mut self,
        addr: usize,
        color: u32,
        z: Option<i32>,
        polyattr: u32,
        shadow: bool,
    ) {
        let dstattr = self.attr_buffer[addr];
        let mut attr = (polyattr & 0xE0F0)
            | ((polyattr >> 8) & 0xFF_0000)
            | ATTR_TRANSLUCENT
            | (dstattr & 0xFF00_1F0F);

        // skip if translucent polygon IDs are equal
        // for shadows, opaque pixels are also checked
        let same_id = if shadow && dstattr & ATTR_TRANSLUCENT == 0 {
            (dstattr ^ polyattr) & 0x3F00_0000 == 0
        } else {
            (dstattr ^ attr) & 0x007F_0000 == 0
        };
        if same_id {
            return;
        }

        // fog flag
        if dstattr & ATTR_FOG == 0 {
            attr &= !ATTR_FOG;
        }

        let color = self.alpha_blend(color, self.color_buffer[addr], color >> 24);

        if let Some(z) = z {
            self.depth_buffer[addr] = z.cast_unsigned();
        }
        self.color_buffer[addr] = color;
        self.attr_buffer[addr] = attr;
    }

    fn render_shadow_mask_scanline(&mut self, rp: &mut RendererPolygon, y: i32) {
        let nds = self.nds;
        let gpu3d = &nds.gpu.gpu3d;
        let polygon = &gpu3d.polygon_ram[rp.index as usize];

        let depth_test = DepthTest::new(polygon);

        let stencil_line = (y & 0x1) as usize;
        if !self.prev_is_shadow_mask {
            self.stencil_buffer[stencil_line].fill(0);
        }
        self.prev_is_shadow_mask = true;

        rp.update_edges(gpu3d, polygon, y);
        // CHECKME: edge fill rules for opaque shadow mask polygons
        let span = Span::new(gpu3d, polygon, rp, y);

        // color/texcoord attributes aren't needed for shadow masks
        // all the pixels are guaranteed to have the same alpha
        // even if a texture is used (decal blending is used for shadows)
        // similarly, we can perform alpha test early (checkme)
        let polyalpha = (polygon.attr >> 16) & 0x1F;
        let polyalpha = if polyalpha == 0 { 31 } else { polyalpha };
        if polyalpha <= u32::from(gpu3d.render_alpha_ref) {
            return; // without stepping, as melonDS
        }

        // in wireframe mode, there are special rules for equal Z (TODO)

        let mut interp_x = Interpolator::<false>::new(
            span.xstart,
            span.xend.wrapping_add(1),
            span.left.w,
            span.right.w,
            polygon.w_buffer,
        );

        // for shadow masks: set stencil bits where the depth test fails.
        // draw nothing.
        span.for_each_pixel(polygon, y, |x, _, _| {
            let addr = pixel_addr(x, y);
            interp_x.set_x(x);
            let z = interp_x.interpolate_z(span.left.z, span.right.z);

            let fails = |addr: usize| {
                !depth_test.passes(self.depth_buffer[addr], z, self.attr_buffer[addr])
            };
            let stencil = &mut self.stencil_buffer[stencil_line][x as usize];
            if fails(addr) {
                *stencil = 1;
            }
            if self.attr_buffer[addr] & ATTR_EDGES != 0 && fails(addr.wrapping_add(BUFFER_SIZE)) {
                *stencil |= 0x2;
            }
            false
        });

        rp.step();
    }

    fn render_polygon_scanline(&mut self, rp: &mut RendererPolygon, y: i32) {
        let nds = self.nds;
        let gpu3d = &nds.gpu.gpu3d;
        let polygon = &gpu3d.polygon_ram[rp.index as usize];

        let polyattr =
            (polygon.attr & 0x3F00_8000) | if polygon.facing_view { 0 } else { ATTR_BACK_FACING };

        let depth_test = DepthTest::new(polygon);

        self.prev_is_shadow_mask = false;

        rp.update_edges(gpu3d, polygon, y);
        let span = Span::new(gpu3d, polygon, rp, y);

        // interpolate attributes along Y
        // R, G, B, S, T
        let attributes = |end: &SpanEnd| {
            let between = |cur: i32, next: i32| end.interp.interpolate(cur, next);
            let (cur, next) = (end.cur, end.next);
            [
                between(cur.final_color[0], next.final_color[0]),
                between(cur.final_color[1], next.final_color[1]),
                between(cur.final_color[2], next.final_color[2]),
                between(cur.tex_coords[0].into(), next.tex_coords[0].into()),
                between(cur.tex_coords[1].into(), next.tex_coords[1].into()),
            ]
        };
        let left = attributes(&span.left);
        let right = attributes(&span.right);

        // in wireframe mode, there are special rules for equal Z (TODO)

        let mut interp_x = Interpolator::<false>::new(
            span.xstart,
            span.xend.wrapping_add(1),
            span.left.w,
            span.right.w,
            polygon.w_buffer,
        );
        let antialias = gpu3d.render_disp_cnt & DISP_ANTIALIAS != 0;

        span.for_each_pixel(polygon, y, |x, edge, coverage| {
            let mut addr = pixel_addr(x, y);
            let mut dstattr = self.attr_buffer[addr];

            // check stencil buffer for shadows
            if polygon.is_shadow {
                let stencil = self.stencil_buffer[(y & 0x1) as usize][x as usize];
                if stencil == 0 {
                    return false;
                }
                if stencil & 0x1 == 0 {
                    addr = addr.wrapping_add(BUFFER_SIZE);
                }
                if stencil & 0x2 == 0 {
                    dstattr &= !ATTR_EDGES; // quick way to prevent drawing the shadow under antialiased edges
                }
            }

            interp_x.set_x(x);

            let z = interp_x.interpolate_z(span.left.z, span.right.z);

            // if depth test against the topmost pixel fails, test
            // against the pixel underneath
            if !depth_test.passes(self.depth_buffer[addr], z, dstattr) {
                if dstattr & ATTR_EDGES == 0 || addr >= BUFFER_SIZE {
                    return false;
                }

                addr = addr.wrapping_add(BUFFER_SIZE);
                dstattr = self.attr_buffer[addr];
                if !depth_test.passes(self.depth_buffer[addr], z, dstattr) {
                    return false;
                }
            }

            let at_x = |i: usize| interp_x.interpolate(left[i], right[i]);
            let vertex_color =
                [at_x(0), at_x(1), at_x(2)].map(|val| (val >> 3).cast_unsigned() & 0xFF);
            let color = self.render_pixel(polygon, vertex_color, at_x(3) as i16, at_x(4) as i16);
            let alpha = color >> 24;

            // alpha test
            if alpha <= u32::from(gpu3d.render_alpha_ref) {
                return false;
            }

            if alpha == 31 {
                let mut attr = polyattr | edge;

                // anti-aliasing: all edges are rendered
                let at_edge = antialias && edge != 0;
                if at_edge {
                    attr |= coverage << 8;

                    // push old pixel down if needed
                    if addr < BUFFER_SIZE {
                        let below = addr.wrapping_add(BUFFER_SIZE);
                        self.color_buffer[below] = self.color_buffer[addr];
                        self.depth_buffer[below] = self.depth_buffer[addr];
                        self.attr_buffer[below] = self.attr_buffer[addr];
                    }
                }

                self.depth_buffer[addr] = z.cast_unsigned();
                self.color_buffer[addr] = color;
                self.attr_buffer[addr] = attr;
                at_edge
            } else {
                let z = (polygon.attr & (1 << 11) != 0).then_some(z);
                self.plot_translucent_pixel(addr, color, z, polyattr, polygon.is_shadow);

                // blend with bottom pixel too, if needed
                if dstattr & ATTR_EDGES != 0 && addr < BUFFER_SIZE {
                    let below = addr.wrapping_add(BUFFER_SIZE);
                    self.plot_translucent_pixel(below, color, z, polyattr, polygon.is_shadow);
                }
                false
            }
        });

        rp.step();
    }

    fn render_scanline(&mut self, polygons: &mut [RendererPolygon], y: i32) {
        let nds = self.nds;
        for rp in polygons {
            let polygon = &nds.gpu.gpu3d.polygon_ram[rp.index as usize];
            // at least one line
            if y >= polygon.y_top && (y < polygon.y_bottom || y == polygon.y_top) {
                if polygon.is_shadow_mask {
                    self.render_shadow_mask_scanline(rp, y);
                } else {
                    self.render_polygon_scanline(rp, y);
                }
            }
        }
    }

    // ---- Final pass --------------------------

    fn calculate_fog_density(&self, addr: usize) -> u32 {
        let gpu3d = &self.nds.gpu.gpu3d;

        // technically: Z difference is shifted right by two, then shifted left by fog shift
        // then bit 0-16 are the fractional part and bit 17-31 are the density index
        // on hardware, the final value can overflow the 32-bit range with a shift big enough,
        // causing fog to 'wrap around' and accidentally apply to larger Z ranges
        let z = self.depth_buffer[addr]
            .checked_sub(gpu3d.render_fog_offset)
            .map_or(0, |z| (z >> 2).wrapping_shl(gpu3d.render_fog_shift));

        let (densityid, densityfrac) =
            if z >> 17 >= 32 { (32, 0) } else { ((z >> 17) as usize, z & 0x1_FFFF) };

        // checkme (may be too precise?)
        let [low, high] =
            [densityid, densityid.wrapping_add(1)].map(|i| gpu3d.render_fog_density_table[i]);
        let density = mix(high.into(), low.into(), densityfrac, 17);
        if density >= 127 { 128 } else { density }
    }

    fn scanline_final_pass(&mut self, y: i32) {
        // to consider:
        // clearing all polygon fog flags if the master flag isn't set?
        // merging all final pass loops into one?

        let disp_cnt = self.nds.gpu.gpu3d.render_disp_cnt;
        if disp_cnt & DISP_EDGE_MARKING != 0 {
            self.mark_edges(y);
        }
        if disp_cnt & DISP_FOG != 0 {
            self.apply_fog(y, disp_cnt & DISP_FOG_ALPHA_ONLY == 0);
        }
        if disp_cnt & DISP_ANTIALIAS != 0 {
            self.blend_edges(y);
        }
    }

    /// edge marking
    /// only applied to topmost pixels
    fn mark_edges(&mut self, y: i32) {
        let nds = self.nds;
        for x in 0..256 {
            let addr = pixel_addr(x, y);

            let attr = self.attr_buffer[addr];
            if attr & ATTR_EDGES == 0 {
                continue;
            }

            let polyid = attr >> 24; // opaque polygon IDs are used for edgemarking
            let z = self.depth_buffer[addr];

            let in_front_of =
                |addr: usize| polyid != self.attr_buffer[addr] >> 24 && z < self.depth_buffer[addr];
            if in_front_of(addr.wrapping_sub(1))
                || in_front_of(addr.wrapping_add(1))
                || in_front_of(addr.wrapping_sub(SCANLINE_WIDTH))
                || in_front_of(addr.wrapping_add(SCANLINE_WIDTH))
            {
                let color = nds.gpu.gpu3d.render_edge_table[((polyid >> 3) & 0x7) as usize];

                self.color_buffer[addr] =
                    pack(unpack_rgb5(color.into()), 0) | (self.color_buffer[addr] & 0xFF00_0000);

                // break antialiasing coverage (checkme)
                self.attr_buffer[addr] = (attr & 0xFFFF_E0FF) | 0x0000_1000;
            }
        }
    }

    /// hardware testing shows that the fog step is 0x80000>>SHIFT
    /// basically, the depth values used in GBAtek need to be
    /// multiplied by 0x200 to match Z-buffer values
    ///
    /// fog is applied to the topmost two pixels, which is required for
    /// proper antialiasing
    // TODO: check the 'fog alpha glitch with small Z' GBAtek talks about
    fn apply_fog(&mut self, y: i32, with_color: bool) {
        let fog_color = self.nds.gpu.gpu3d.render_fog_color;
        let fog = unpack_rgb5(fog_color);
        let fog_alpha = (fog_color >> 16) & 0x1F;

        for x in 0..256 {
            let top = pixel_addr(x, y);
            let has_lower = self.attr_buffer[top] & ATTR_EDGES != 0;
            let lower = has_lower.then(|| top.wrapping_add(BUFFER_SIZE));

            for addr in std::iter::once(top).chain(lower) {
                if self.attr_buffer[addr] & ATTR_FOG == 0 {
                    continue;
                }
                let density = self.calculate_fog_density(addr);

                let color = self.color_buffer[addr];
                let mut rgb = unpack_rgb6(color);
                if with_color {
                    rgb = mix_rgb(fog, rgb, density, 7);
                }
                let alpha = mix(fog_alpha, (color >> 24) & 0x1F, density, 7);
                self.color_buffer[addr] = pack(rgb, alpha);
            }
        }
    }

    /// anti-aliasing
    ///
    /// edges were flagged and their coverages calculated during rendering
    /// this is where such edge pixels are blended with the pixels underneath
    fn blend_edges(&mut self, y: i32) {
        for x in 0..256 {
            let addr = pixel_addr(x, y);

            let attr = self.attr_buffer[addr];
            let coverage = (attr >> 8) & 0x1F;
            if attr & ATTR_EDGES == 0 || coverage == 0x1F {
                continue;
            }

            let bottom = self.color_buffer[addr.wrapping_add(BUFFER_SIZE)];
            if coverage == 0 {
                self.color_buffer[addr] = bottom;
                continue;
            }

            let top = self.color_buffer[addr];
            let coverage = coverage.wrapping_add(1);

            // only blend color if the bottom pixel isn't fully transparent
            let bottom_alpha = (bottom >> 24) & 0x1F;
            let mut rgb = unpack_rgb6(top);
            if bottom_alpha > 0 {
                rgb = mix_rgb(rgb, unpack_rgb6(bottom), coverage, 5);
            }

            // alpha is always blended
            let alpha = mix((top >> 24) & 0x1F, bottom_alpha, coverage, 5);

            self.color_buffer[addr] = pack(rgb, alpha);
        }
    }

    // ---- Frames ------------------------------

    fn clear_buffers(&mut self) {
        let nds = self.nds;
        let gpu3d = &nds.gpu.gpu3d;
        let (attr1, attr2) = (gpu3d.render_clear_attr1, gpu3d.render_clear_attr2);

        let depth = |val: u32| (val & 0x7FFF).wrapping_mul(0x200).wrapping_add(0x1FF);
        let clearz = depth(attr2);
        let polyid = attr1 & 0x3F00_0000; // this sets the opaque polygonID

        // TODO: confirm color conversion
        let color = pack(unpack_rgb5(attr1), (attr1 >> 16) & 0x1F);

        // with the screen borders, for edge marking
        self.color_buffer[..BUFFER_SIZE].fill(0);
        self.depth_buffer[..BUFFER_SIZE].fill(clearz);
        self.attr_buffer[..BUFFER_SIZE].fill(polyid);

        // clear the screen

        for y in 0..192 {
            let start = pixel_addr(0, y);
            let line = start..start.wrapping_add(256);

            if gpu3d.render_disp_cnt & DISP_CLEAR_IMAGE == 0 {
                self.color_buffer[line.clone()].fill(color);
                self.attr_buffer[line].fill(polyid | (attr1 & 0x8000));
                continue;
            }

            let xoff = (attr2 >> 16) & 0xFF;
            let yoff = (attr2 >> 24).wrapping_add(y.cast_unsigned()) & 0xFF;
            for (addr, x) in line.zip(xoff..) {
                let offset = (yoff << 9) | ((x & 0xFF) << 1);
                let val2: u16 = unsafe { self.texture.read(0x4_0000 | offset) };
                let val3: u16 = unsafe { self.texture.read(0x6_0000 | offset) };

                // TODO: confirm color conversion
                let alpha = if val2 & 0x8000 != 0 { 0x1F } else { 0 };
                self.color_buffer[addr] = pack(unpack_rgb5(val2.into()), alpha);
                self.depth_buffer[addr] = depth(val3.into());
                self.attr_buffer[addr] = polyid | u32::from(val3 & 0x8000);
            }
        }
    }

    /// `scanline_done` is called for each of the 192.
    fn render_frame(&mut self, scanline_done: impl Fn()) {
        self.clear_buffers();

        let nds = self.nds;
        let gpu3d = &nds.gpu.gpu3d;
        let mut polygons = std::mem::take(&mut self.polygon_list);
        polygons.clear();
        polygons.extend(
            gpu3d.render_polygon_ram[..gpu3d.render_num_polygons as usize]
                .iter()
                .filter(|index| !gpu3d.polygon_ram[**index as usize].degenerate)
                .map(|index| RendererPolygon::new(gpu3d, *index)),
        );

        self.render_scanline(&mut polygons, 0);

        for y in 1_i32..192 {
            self.render_scanline(&mut polygons, y);
            self.scanline_final_pass(y.wrapping_sub(1));
            scanline_done();
        }

        self.scanline_final_pass(191);
        scanline_done();

        self.polygon_list = polygons;
    }
}

// ---- Threading ------------------------------

/// What the render thread has been asked for and how far it has got.
#[derive(Clone, Copy, Default)]
struct Progress {
    /// Cleared to stop the render thread.
    running: bool,
    /// A frame was asked for and is not finished.
    busy: bool,
    /// If no rendering is needed for it.
    frame_identical: bool,
    /// How many of its scanlines are finished.
    scanlines: u32,
}

/// melonDS has three semaphores here (render start, render done, scanline count),
/// whose counts have to come out even in every frame. A VCount write (which games
/// do to stay in step with their wireless host) aborts a frame halfway through that,
/// and may leave the main thread waiting for a post that never comes. This only
/// waits while the render thread is busy, which always ends.
#[derive(Default)]
struct Shared {
    progress: Mutex<Progress>,
    changed: Condvar,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut self.progress.lock().unwrap_or_else(PoisonError::into_inner));
        self.changed.notify_all();
    }

    fn wait_while(&self, mut condition: impl FnMut(&Progress) -> bool) -> Progress {
        let progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        *self
            .changed
            .wait_while(progress, |progress| condition(progress))
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Used by the main thread before it changes what a frame is rendered from.
    fn wait_until_idle(&self) {
        _ = self.wait_while(|progress| progress.busy);
    }

    /// Used by the main thread to tell the render thread to start rendering a frame
    fn start(&self, frame_identical: bool) {
        self.update(|progress| {
            progress.busy = true;
            progress.frame_identical = frame_identical;
            progress.scanlines = 0;
        });
    }
}

/// Both threads have one.
#[derive(Clone, Copy)]
struct RasterizerPtr(*mut Rasterizer);

// SAFETY: the threads take turns at what it points to, by `Shared`.
unsafe impl Send for RasterizerPtr {}

impl RasterizerPtr {
    #[allow(clippy::mut_from_ref, reason = "the threads take turns")]
    const fn get(&self) -> &mut Rasterizer {
        unsafe { &mut *self.0 }
    }
}

fn render_thread_func(rasterizer: RasterizerPtr, shared: &Shared) {
    loop {
        // Wait for a notice from the main thread to start rendering (or to stop entirely).
        let asked = shared.wait_while(|progress| progress.running && !progress.busy);
        if !asked.running {
            return;
        }

        // If no rendering is needed, just say we're done.
        if !asked.frame_identical {
            // The main thread may read some scanlines
            // before (the 3D portion of) the entire frame is rasterized.
            rasterizer.get().render_frame(|| {
                shared.update(|progress| progress.scanlines = progress.scanlines.wrapping_add(1));
            });
        }

        // Tell the main thread that we're done rendering
        // and that it's safe to access the GPU state again.
        shared.update(|progress| progress.busy = false);
    }
}

pub struct SoftRenderer3d {
    nds: NdsPtr,
    rasterizer: RasterizerPtr,
    scrolled_line: [u32; 256],

    threaded: bool,
    render_thread: Option<JoinHandle<()>>,
    frame_identical: bool,
    shared: Arc<Shared>,
}

impl Drop for SoftRenderer3d {
    fn drop(&mut self) {
        self.stop_render_thread();
        // SAFETY: the other user is gone
        drop(unsafe { Box::from_raw(self.rasterizer.0) });
    }
}

impl SoftRenderer3d {
    pub(crate) fn new(nds: NdsPtr) -> Self {
        let rasterizer = Box::new(Rasterizer {
            nds,
            texture: MemRegion::NONE,
            tex_pal: MemRegion::NONE,
            color_buffer: boxed_array(0),
            depth_buffer: boxed_array(0),
            attr_buffer: boxed_array(0),
            stencil_buffer: [[0; 256]; 2],
            prev_is_shadow_mask: false,
            polygon_list: Vec::new(),
            _pin: PhantomPinned,
        });
        Self {
            nds,
            rasterizer: RasterizerPtr(Box::into_raw(rasterizer)),
            scrolled_line: [0; 256],
            threaded: false,
            render_thread: None,
            frame_identical: false,
            shared: Arc::default(),
        }
    }

    fn stop_render_thread(&mut self) {
        if let Some(thread) = self.render_thread.take() {
            // Tell the render thread to stop drawing new frames, and finish up the current one.
            self.shared.update(|progress| progress.running = false);

            _ = thread.join();
            self.shared.update(|progress| progress.busy = false);
        }
    }

    pub fn setup_render_thread(&mut self) {
        if !self.threaded {
            return self.stop_render_thread();
        }

        if self.render_thread.is_none() {
            // If the render thread isn't already running...
            let shared = Arc::clone(&self.shared);
            shared.update(|progress| progress.running = true); // "Time for work, render thread!"
            let rasterizer = self.rasterizer;
            self.render_thread = std::thread::Builder::new()
                .name("3D renderer".into())
                .spawn(move || {
                    let rasterizer = rasterizer;
                    render_thread_func(rasterizer, &shared);
                })
                .ok();
        }

        // "Oh, sorry, were you already in the middle of a frame from the last iteration?"
        // "Tell me when you're done, I'll wait here."
        self.shared.wait_until_idle();
    }

    pub fn enable_render_thread(&self) {
        if self.render_thread.is_some() {
            self.shared.start(self.frame_identical);
        }
    }

    pub fn reset(&mut self) {
        // before its thread may start
        self.update_textures();
        self.setup_render_thread();

        let rasterizer = self.rasterizer.get();
        rasterizer.color_buffer.fill(0);
        rasterizer.depth_buffer.fill(0);
        rasterizer.attr_buffer.fill(0);
        rasterizer.prev_is_shadow_mask = false;

        self.enable_render_thread();
    }

    pub const fn is_threaded(&self) -> bool {
        self.threaded
    }

    pub fn set_threaded(&mut self, threaded: bool) {
        if self.threaded != threaded {
            self.threaded = threaded;
            self.update_textures();
            self.setup_render_thread();
            self.enable_render_thread();
        }
    }

    fn update_textures(&self) {
        let gpu = &self.nds.gpu;
        let rasterizer = self.rasterizer.get();
        rasterizer.texture = gpu.vram_flat_texture.region();
        rasterizer.tex_pal = gpu.vram_flat_tex_pal.region();
    }

    pub fn finish_rendering(&self) {
        if self.render_thread.is_some() && !self.nds.gpu.gpu3d.abort_frame {
            self.shared.wait_until_idle();
        }
    }

    pub fn render_frame(&mut self) {
        // an aborted frame may still be rendered from what changes below
        self.shared.wait_until_idle();

        let mut nds = self.nds;
        let gpu = &mut nds.gpu;
        let texture_dirty =
            gpu.vram_dirty_texture.derive_state(&gpu.vram_map_texture, &mut gpu.vram_dirty);
        let tex_pal_dirty =
            gpu.vram_dirty_tex_pal.derive_state(&gpu.vram_map_tex_pal, &mut gpu.vram_dirty);

        let texture_changed = gpu.make_vram_flat_texture_coherent(&texture_dirty);
        let tex_pal_changed = gpu.make_vram_flat_tex_pal_coherent(&tex_pal_dirty);
        self.update_textures();

        let frame_identical =
            !(texture_changed || tex_pal_changed) && nds.gpu.gpu3d.render_frame_identical;
        self.frame_identical = frame_identical;

        if self.render_thread.is_some() {
            // "Render thread, you're up! Get moving."
            self.enable_render_thread();
        } else if !frame_identical {
            self.rasterizer.get().render_frame(|| {});
        }
    }

    pub fn restart_frame(&mut self) {
        self.setup_render_thread();
        self.enable_render_thread();
    }

    /// return one scanline of the framebuffer, with X scroll applied
    pub fn get_line(&mut self, line: u32) -> &[u32; 256] {
        let gpu3d = &self.nds.gpu.gpu3d;
        if gpu3d.abort_frame {
            // TODO this isn't accurate
            self.scrolled_line.fill(0);
            return &self.scrolled_line;
        }

        if self.render_thread.is_some() && line < 192 {
            // We need a scanline, so let's wait for the render thread to finish it.
            _ = self.shared.wait_while(|progress| progress.busy && progress.scanlines <= line);
        }

        let start = pixel_addr(0, line.cast_signed());
        let rawline: &[u32; 256] =
            self.rasterizer.get().color_buffer[start..].first_chunk().expect("a whole line");
        let xpos = u32::from(gpu3d.render_x_pos);
        if xpos == 0 {
            return rawline;
        }

        // apply X scroll
        for (dst, x) in self.scrolled_line.iter_mut().zip(xpos..) {
            *dst = rawline.get((x & 0x1FF) as usize).copied().unwrap_or(0);
        }
        &self.scrolled_line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nds::Nds;

    fn vertex_at(x: i32, y: i32, color: i32, s: i16, t: i16) -> Vertex {
        Vertex {
            final_position: [x, y],
            final_color: [color, 0, 0],
            tex_coords: [s, t],
            ..Vertex::default()
        }
    }

    /// A frame with a square at 100,50 to 108,58, whose red goes to the right.
    fn scene(attr: u32, tex_param: u32) -> (Box<Nds>, SoftRenderer3d) {
        let mut nds = Nds::new_for_test();
        let rend = SoftRenderer3d::new(nds.test_ptr());
        let gpu3d = &mut nds.gpu.gpu3d;
        gpu3d.vertex_ram[..4].copy_from_slice(&[
            vertex_at(100, 50, 0, 0, 0),
            vertex_at(100, 58, 0, 0, 8 << 4),
            vertex_at(108, 58, 0x1FF, 8 << 4, 8 << 4),
            vertex_at(108, 50, 0x1FF, 8 << 4, 0),
        ]);
        let mut polygon = Polygon {
            num_vertices: 4,
            final_z: [0x1000; 10],
            final_w: [0x8000; 10],
            attr,
            tex_param,
            facing_view: true,
            translucent: (attr >> 16) & 0x1F != 31,
            v_top: 0,
            v_bottom: 2,
            y_top: 50,
            y_bottom: 58,
            ..Polygon::default()
        };
        polygon.vertices[..4].copy_from_slice(&[0, 1, 2, 3]);
        gpu3d.polygon_ram[0] = polygon;
        gpu3d.render_polygon_ram[0] = 0;
        gpu3d.render_num_polygons = 1;
        gpu3d.render_disp_cnt = 1;
        gpu3d.render_clear_attr1 = 0x3F1F_7C00; // blue
        (nds, rend)
    }

    const BLUE: u32 = 0x1F3F_0000;

    #[test]
    fn square_is_interpolated() {
        let (_nds, mut rend) = scene(0x001F_0000, 0);
        rend.render_frame();
        assert!(rend.get_line(49).iter().all(|pixel| *pixel == BLUE));
        let line = *rend.get_line(50);
        assert_eq!((line[99], line[108]), (BLUE, BLUE));
        let reds = [0, 63, 127, 191, 255, 319, 383, 447].map(|red| 0x1F00_0000 | red >> 3);
        assert_eq!(line[100..108], reds);
        assert_eq!(*rend.get_line(57), line);
        assert!(rend.get_line(58).iter().all(|pixel| *pixel == BLUE));
    }

    #[test]
    fn scrolling_moves_the_line() {
        let (mut nds, mut rend) = scene(0x001F_0000, 0);
        rend.render_frame();
        nds.gpu.gpu3d.render_x_pos = 0x1F0;
        assert_eq!(rend.get_line(0)[14..18], [0, 0, BLUE, BLUE]);
        nds.gpu.gpu3d.render_x_pos = 0x010;
        assert_eq!(rend.get_line(0)[238..242], [BLUE, BLUE, 0, 0]);
    }

    #[test]
    fn textures_and_translucency() {
        // 16 colors, 8x8, color 0 transparent; decal, alpha 15
        let (mut nds, mut rend) = scene(0x000F_0010, 3 << 26 | 1 << 29);
        let gpu = &mut nds.gpu;
        gpu.map_vram(0, 0x83); // texture slot 0
        gpu.map_vram(4, 0x83); // palette
        // through the LCDC view, before they were mapped elsewhere
        gpu.vram[0].bytes_mut()[..4].copy_from_slice(&0x1111_0021_u32.to_le_bytes());
        gpu.vram[4].bytes_mut()[2..6].copy_from_slice(&[0xE0, 0x03, 0x1F, 0x00]);
        gpu.vram_dirty[0].set(0);
        gpu.vram_dirty[4].set(0);
        gpu.gpu3d.render_disp_cnt |= DISP_BLEND;
        rend.render_frame();
        let line = *rend.get_line(50);
        let half_blue = 0x1F1F_0000;
        assert_eq!(line[100], half_blue | 0x1F00, "green");
        assert_eq!(line[101], half_blue | 0x1F, "red");
        assert_eq!(line[102] & 0xFFFF, (127 >> 3) >> 1, "transparent decal is the vertex color");
    }

    #[test]
    fn threaded_output_is_the_same() {
        let (_nds, mut rend) = scene(0x001F_0000, 0);
        rend.render_frame();
        let lines: Vec<[u32; 256]> = (0..192).map(|y| *rend.get_line(y)).collect();

        rend.set_threaded(true);
        for _ in 0..3 {
            for (y, line) in (0..).zip(&lines) {
                assert_eq!(rend.get_line(y), line);
            }
            rend.finish_rendering();
            rend.render_frame();
        }
    }

    /// What a VCount write can do to the order of a frame's steps.
    #[test]
    fn no_order_of_steps_hangs_the_thread() {
        let (nds, mut rend) = scene(0x001F_0000, 0);
        let mut nds = nds;
        rend.render_frame();
        let line = *rend.get_line(50);
        rend.set_threaded(true);

        for _ in 0..200 {
            // read twice, with no frame started in between
            for y in (0..192).chain(0..192) {
                _ = rend.get_line(y);
            }
            rend.finish_rendering();
            rend.finish_rendering();
            // started twice, then aborted
            rend.render_frame();
            rend.render_frame();
            nds.gpu.gpu3d.abort_frame = true;
            rend.finish_rendering();
            rend.restart_frame();
            nds.gpu.gpu3d.abort_frame = false;
            // finished before it is read
            rend.finish_rendering();
            assert_eq!(*rend.get_line(50), line);
        }
    }
}
