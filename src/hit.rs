//! Spatial hit testing for hover and selection.
//!
//! The layout registers every drawn mark (a bar's rectangle, or a small
//! box around a point) in a [`HitIndex`]: a uniform grid over the plot
//! area. A query looks only at the cells near the pointer. Invariants:
//!
//! * **Bounded build.** The grid has at most [`MAX_GRID`] × [`MAX_GRID`]
//!   cells, and the total number of cell entries is capped at
//!   [`MAX_ENTRIES`]. Past the cap the index stops bucketing and answers
//!   queries by a linear scan over the items, which is bounded by the
//!   number of drawn marks (itself bounded by `ChartLimits`).
//! * **Bounded query.** A query visits the cells within the search radius
//!   (at most `MAX_GRID²`) and the items in them.
//! * **Deterministic ties.** Among marks at the same distance, the smaller
//!   bubble wins (it is drawn on top), then the lowest series index, then
//!   the lowest point index. Results never depend on hash order or memory
//!   addresses.
//! * **Exact shapes.** Each mark is bucketed by its bounding box but
//!   measured by its real shape: a rectangle (bars, small points), a circle
//!   (bubbles) or an annular sector (pie and donut slices, tested in polar
//!   coordinates).
//! * **Hostile coordinates.** A non-finite query point returns `None`.
//! * **Legend first.** [`HitTarget`] queries
//!   ([`ChartLayout::hit_target`](crate::ChartLayout::hit_target)) test the
//!   legend boxes before the index, so a click on a legend entry never
//!   falls through to a mark under it.

use std::f32::consts::TAU;

use svg_flat::{Point, Rect};

use crate::num::{clamp_f32, to_count};

/// Maximum grid cells along each axis.
pub const MAX_GRID: usize = 64;

/// Maximum number of (cell, item) entries before the index falls back to
/// a linear scan.
pub const MAX_ENTRIES: usize = 1 << 22;

/// The mark under (or nearest to) a query point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitResult {
    /// Index of the series in the chart.
    pub series: usize,
    /// Index of the point in the caller's data vectors.
    pub index: usize,
    /// Data x value.
    pub x: f64,
    /// Data y value.
    pub y: f64,
    /// Pixel position of the mark's anchor (point center or bar top).
    pub anchor: Point,
    /// Distance in pixels from the query point to the mark (0 inside it).
    pub distance: f32,
}

/// A description of a hit mark, from [`Chart::describe`](crate::Chart::describe):
/// what a tooltip, a status bar or a screen reader would say about it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct HitInfo<'a> {
    /// The series' name (as given, not truncated).
    pub series_name: &'a str,
    /// The mark's category, slice or spoke name, as given; `None` for
    /// scatter points and bubbles, on a non-categorical x axis, and when
    /// the chart has no category at that position.
    pub label: Option<&'a str>,
    /// The mark's data value (a bar's own value, not its stacked top).
    pub value: f64,
}

/// What a pointer position is over: a legend item or a mark (see
/// [`Chart::hit_target`](crate::Chart::hit_target)).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum HitTarget {
    /// A drawn mark (the same result as
    /// [`Chart::hit_test`](crate::Chart::hit_test)).
    Mark(HitResult),
    /// A legend entry: toggle it with
    /// [`Chart::toggled`](crate::Chart::toggled).
    LegendItem {
        /// Index of the entry's series.
        series_index: usize,
        /// For a pie or donut legend, the slice's index in the caller's
        /// values.
        slice: Option<usize>,
    },
}

/// One registered mark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HitItem {
    pub series: usize,
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub anchor: Point,
    /// Bounding box, used for bucketing.
    pub rect: Rect,
    pub shape: HitShape,
}

/// The exact shape of a registered mark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HitShape {
    /// The bounding box itself.
    Rect,
    /// A disc.
    Circle { center: Point, radius: f32 },
    /// An annular sector between radii `inner..=outer` and angles
    /// `start..=end` (radians, clockwise on screen, `end - start <= TAU`).
    Sector {
        center: Point,
        inner: f32,
        outer: f32,
        start: f32,
        end: f32,
    },
}

impl HitShape {
    /// Distance from `p` to the shape whose bounding box is `rect` (0 inside).
    fn distance(&self, rect: &Rect, p: Point) -> f32 {
        match *self {
            HitShape::Rect => rect_distance(rect, p),
            HitShape::Circle { center, radius } => (dist(center, p) - radius).max(0.0),
            HitShape::Sector {
                center,
                inner,
                outer,
                start,
                end,
            } => sector_distance(center, inner, outer, start, end, p),
        }
    }
}

/// Euclidean distance.
fn dist(a: Point, b: Point) -> f32 {
    ((a.x - b.x) * (a.x - b.x) + (a.y - b.y) * (a.y - b.y)).sqrt()
}

/// Distance from `p` to an annular sector (0 inside). Inside the angular
/// range the nearest point is radial; outside it, the nearest point lies
/// on one of the two straight edges.
fn sector_distance(c: Point, inner: f32, outer: f32, start: f32, end: f32, p: Point) -> f32 {
    let (dx, dy) = (p.x - c.x, p.y - c.y);
    let d = (dx * dx + dy * dy).sqrt();
    let sweep = end - start;
    let rel = (dy.atan2(dx) - start).rem_euclid(TAU);
    if sweep >= TAU || rel <= sweep || d == 0.0 {
        return (inner - d).max(d - outer).max(0.0);
    }
    let edge = |a: f32| {
        let (s, co) = a.sin_cos();
        segment_distance(
            Point::new(c.x + inner * co, c.y + inner * s),
            Point::new(c.x + outer * co, c.y + outer * s),
            p,
        )
    };
    edge(start).min(edge(end))
}

/// Distance from `p` to the segment `a..b`.
fn segment_distance(a: Point, b: Point, p: Point) -> f32 {
    let (vx, vy) = (b.x - a.x, b.y - a.y);
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 0.0 {
        clamp_f32(((p.x - a.x) * vx + (p.y - a.y) * vy) / len2, 0.0, 1.0)
    } else {
        0.0
    };
    dist(Point::new(a.x + t * vx, a.y + t * vy), p)
}

/// A uniform-grid spatial index over the plot area.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct HitIndex {
    items: Vec<HitItem>,
    area: Option<Rect>,
    cols: usize,
    rows: usize,
    /// CSR layout: items of cell `c` are `entries[starts[c]..starts[c + 1]]`.
    starts: Vec<u32>,
    entries: Vec<u32>,
    linear: bool,
}

impl HitIndex {
    /// Builds an index of `items` over `area`.
    pub(crate) fn build(area: Rect, items: Vec<HitItem>) -> HitIndex {
        let mut index = HitIndex {
            items,
            area: Some(area),
            cols: MAX_GRID,
            rows: MAX_GRID,
            ..HitIndex::default()
        };
        if index.items.len() > u32::MAX as usize || area.width() <= 0.0 || area.height() <= 0.0 {
            index.linear = true;
            return index;
        }
        let cells = index.cols * index.rows;
        // Count pass, bounded by MAX_ENTRIES.
        let mut counts = vec![0u32; cells + 1];
        let mut total = 0usize;
        for item in &index.items {
            let (c0, c1, r0, r1) = index.cell_span(&item.rect);
            total = total.saturating_add((c1 - c0 + 1) * (r1 - r0 + 1));
            if total > MAX_ENTRIES {
                index.linear = true;
                return index;
            }
            for r in r0..=r1 {
                for c in c0..=c1 {
                    if let Some(n) = counts.get_mut(r * index.cols + c + 1) {
                        *n += 1;
                    }
                }
            }
        }
        for i in 1..counts.len() {
            let prev = counts.get(i - 1).copied().unwrap_or(0);
            if let Some(n) = counts.get_mut(i) {
                *n += prev;
            }
        }
        let mut fill = counts.clone();
        let mut entries = vec![0u32; total];
        for (k, item) in index.items.iter().enumerate() {
            let (c0, c1, r0, r1) = index.cell_span(&item.rect);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    if let Some(pos) = fill.get_mut(r * index.cols + c)
                        && let Some(slot) = entries.get_mut(*pos as usize)
                    {
                        *slot = k as u32;
                        *pos += 1;
                    }
                }
            }
        }
        index.starts = counts;
        index.entries = entries;
        index
    }

    /// The registered marks, in registration order.
    pub(crate) fn items(&self) -> impl Iterator<Item = &HitItem> {
        self.items.iter()
    }

    /// Number of registered marks.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// `true` when no mark is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The nearest mark within `radius` pixels of `(x, y)`, if any.
    #[must_use]
    pub fn query(&self, x: f32, y: f32, radius: f32) -> Option<HitResult> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let radius = if radius.is_finite() { radius.max(0.0) } else { 0.0 };
        let p = Point::new(x, y);
        let probe = Rect::from_xywh(x - radius, y - radius, 2.0 * radius, 2.0 * radius);
        let mut best: Option<(f32, usize)> = None;
        let mut consider = |k: usize| {
            let Some(item) = self.items.get(k) else { return };
            let d = item.shape.distance(&item.rect, p);
            if d > radius {
                return;
            }
            let better = match best {
                None => true,
                Some((bd, bk)) => {
                    let b = self
                        .items
                        .get(bk)
                        .map_or((f32::INFINITY, usize::MAX, usize::MAX), tie_key);
                    d < bd || (d == bd && tie_key(item) < b)
                }
            };
            if better {
                best = Some((d, k));
            }
        };
        if self.linear {
            (0..self.items.len()).for_each(&mut consider);
        } else {
            let area = self.area?;
            if !probe.intersects(&area) {
                return None;
            }
            let (c0, c1, r0, r1) = self.cell_span(&probe);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    let cell = r * self.cols + c;
                    let (Some(&s), Some(&e)) = (self.starts.get(cell), self.starts.get(cell + 1)) else {
                        continue;
                    };
                    for &k in self.entries.get(s as usize..e as usize).unwrap_or(&[]) {
                        consider(k as usize);
                    }
                }
            }
        }
        let (distance, k) = best?;
        let item = self.items.get(k)?;
        Some(HitResult {
            series: item.series,
            index: item.index,
            x: item.x,
            y: item.y,
            anchor: item.anchor,
            distance,
        })
    }

    /// Inclusive cell column and row ranges covered by `r` (clamped).
    fn cell_span(&self, r: &Rect) -> (usize, usize, usize, usize) {
        let Some(area) = self.area else { return (0, 0, 0, 0) };
        let col = |x: f32| {
            let t = clamp_f32((x - area.x0) / area.width(), 0.0, 1.0);
            to_count(t * self.cols as f32, self.cols - 1)
        };
        let row = |y: f32| {
            let t = clamp_f32((y - area.y0) / area.height(), 0.0, 1.0);
            to_count(t * self.rows as f32, self.rows - 1)
        };
        let (c0, c1) = (col(r.x0), col(r.x1));
        let (r0, r1) = (row(r.y0), row(r.y1));
        (c0.min(c1), c0.max(c1), r0.min(r1), r0.max(r1))
    }
}

/// Tie-break order among marks at the same distance: the smaller circle
/// first (bubbles are drawn largest first, so a smaller one lies on top of
/// a larger one under the pointer), then series, then point. Other shapes
/// count as radius 0.
fn tie_key(item: &HitItem) -> (f32, usize, usize) {
    let r = match item.shape {
        HitShape::Circle { radius, .. } if radius.is_finite() => radius,
        _ => 0.0,
    };
    (r, item.series, item.index)
}

/// Distance from `p` to the rectangle `r` (0 inside).
fn rect_distance(r: &Rect, p: Point) -> f32 {
    let dx = (r.x0 - p.x).max(p.x - r.x1).max(0.0);
    let dy = (r.y0 - p.y).max(p.y - r.y1).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(series: usize, index: usize, x: f32, y: f32) -> HitItem {
        HitItem {
            series,
            index,
            x: f64::from(x),
            y: f64::from(y),
            anchor: Point::new(x, y),
            rect: Rect::from_xywh(x - 1.0, y - 1.0, 2.0, 2.0),
            shape: HitShape::Rect,
        }
    }

    #[test]
    fn circles_and_sectors_are_exact() {
        let c = Point::new(50.0, 50.0);
        let disc = HitShape::Circle {
            center: c,
            radius: 10.0,
        };
        let bb = Rect::from_xywh(40.0, 40.0, 20.0, 20.0);
        // The bounding box corner is outside the disc.
        assert!(disc.distance(&bb, Point::new(41.0, 41.0)) > 0.0);
        assert_eq!(disc.distance(&bb, Point::new(55.0, 50.0)), 0.0);
        // A quarter ring from 12 o'clock to 3 o'clock (screen y down).
        let q = HitShape::Sector {
            center: c,
            inner: 10.0,
            outer: 20.0,
            start: -std::f32::consts::FRAC_PI_2,
            end: 0.0,
        };
        assert_eq!(q.distance(&bb, Point::new(60.0, 40.0)), 0.0);
        assert!((q.distance(&bb, Point::new(50.0, 50.0)) - 10.0).abs() < 1e-4);
        assert!((q.distance(&bb, Point::new(75.0, 50.0)) - 5.0).abs() < 1e-4);
        // Just counter-clockwise of the start edge: distance to that edge.
        assert!((q.distance(&bb, Point::new(47.0, 35.0)) - 3.0).abs() < 1e-4);
        // Below the ring (6 o'clock) is far outside.
        assert!(q.distance(&bb, Point::new(50.0, 65.0)) > 10.0);
    }

    #[test]
    fn nearest_and_ties() {
        let area = Rect::from_xywh(0.0, 0.0, 100.0, 100.0);
        let idx = HitIndex::build(
            area,
            vec![item(1, 0, 50.0, 50.0), item(0, 3, 50.0, 50.0), item(0, 1, 10.0, 10.0)],
        );
        let hit = idx.query(51.0, 50.0, 5.0).unwrap();
        assert_eq!((hit.series, hit.index), (0, 3));
        assert_eq!(idx.query(90.0, 90.0, 5.0), None);
        assert_eq!(idx.query(f32::NAN, 0.0, 5.0), None);
    }

    #[test]
    fn degenerate_area_falls_back_to_scan() {
        let idx = HitIndex::build(Rect::from_xywh(0.0, 0.0, 0.0, 0.0), vec![item(0, 0, 0.0, 0.0)]);
        assert!(idx.query(0.5, 0.5, 2.0).is_some());
    }
}
