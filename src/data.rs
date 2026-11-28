//! Stage 1: data ingestion and sanitization.
//!
//! Every value that reaches a scale, a layout or the scene passes through
//! [`sanitize`] first. The module owns these invariants:
//!
//! * **Only finite pairs survive.** A point whose x or y is `NaN` or
//!   infinite is dropped and counted in [`SanitizeReport::non_finite`].
//!   Nothing downstream ever sees a non-finite data value.
//! * **Mismatched lengths never panic.** When explicit x values are given,
//!   the series is truncated to the shorter of the two vectors and the
//!   difference is counted in [`SanitizeReport::length_mismatch`].
//! * **Input work is bounded.** At most
//!   [`ChartLimits::max_points_per_series`] input pairs are read; the rest
//!   are counted in [`SanitizeReport::over_limit`] and ignored.
//! * **Render work is bounded.** Line, area and scatter series longer than
//!   [`ChartLimits::max_render_points`] are reduced with
//!   Largest-Triangle-Three-Buckets ([`lttb`]), which keeps the visual
//!   extremes of the curve. Bar series are capped at
//!   [`ChartLimits::max_categories`] instead, since every bar is drawn.
//! * **Original indices are kept.** Each [`DataPoint`] remembers the index
//!   it had in the caller's vectors, so hit-test results refer to the
//!   caller's data even after filtering and downsampling.
//! * **Empty is valid.** An empty or fully non-finite series sanitizes to
//!   zero points; the chart then draws axes and no marks.
//!
//! All work here is linear in the number of points read, and polls the
//! chart's cancel flag every [`CANCEL_POLL_POINTS`] points.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use svg_flat::{Color, SvgDocument};

use crate::{ChartError, ChartLimits};

/// How often (in points) long loops check the cancel flag.
pub const CANCEL_POLL_POINTS: usize = 1 << 16;

/// The visual mark a series is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Mark {
    /// A polyline through the points.
    #[default]
    Line,
    /// A line with a gradient-filled area down to the baseline.
    Area,
    /// One bar per point (grouped with other bar series, or stacked when
    /// [`Chart::stacked`](crate::Chart::stacked) is set).
    Bar,
    /// One circle (or icon) per point.
    Scatter,
}

/// One data series: values, the mark that draws them and optional styling.
///
/// Values are stored as given. Nothing is validated at construction time:
/// sanitization happens when the chart is laid out, so building a series
/// from hostile data is always cheap and never fails.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    name: String,
    mark: Mark,
    xs: Option<Vec<f64>>,
    ys: Vec<f64>,
    color: Option<Color>,
    icon: Option<IconRef>,
}

/// A shared icon compared by identity (an `SvgDocument` has no structural
/// equality).
#[derive(Clone, Debug)]
struct IconRef(Arc<SvgDocument>);

impl PartialEq for IconRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Series {
    /// A series of `ys` drawn with `mark`; x values are the indices
    /// `0, 1, 2, …` (or category slots for bar charts).
    #[must_use]
    pub fn new(name: impl Into<String>, mark: Mark, ys: impl Into<Vec<f64>>) -> Self {
        Series {
            name: name.into(),
            mark,
            xs: None,
            ys: ys.into(),
            color: None,
            icon: None,
        }
    }

    /// A line series.
    #[must_use]
    pub fn line(name: impl Into<String>, ys: impl Into<Vec<f64>>) -> Self {
        Self::new(name, Mark::Line, ys)
    }

    /// An area series (a line with a gradient fill down to the baseline).
    #[must_use]
    pub fn area(name: impl Into<String>, ys: impl Into<Vec<f64>>) -> Self {
        Self::new(name, Mark::Area, ys)
    }

    /// A bar series.
    #[must_use]
    pub fn bar(name: impl Into<String>, ys: impl Into<Vec<f64>>) -> Self {
        Self::new(name, Mark::Bar, ys)
    }

    /// A scatter series.
    #[must_use]
    pub fn scatter(name: impl Into<String>, ys: impl Into<Vec<f64>>) -> Self {
        Self::new(name, Mark::Scatter, ys)
    }

    /// Sets explicit x values. If the lengths of `xs` and the y values
    /// differ, the longer one is truncated during sanitization.
    #[must_use]
    pub fn with_x(mut self, xs: impl Into<Vec<f64>>) -> Self {
        self.xs = Some(xs.into());
        self
    }

    /// Overrides the palette color for this series.
    #[must_use]
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// An SVG icon shown in the legend and, for scatter series, as the
    /// point marker. The document is drawn through
    /// [`VectorScene::push_document`](svg_flat::VectorScene::push_document).
    #[must_use]
    pub fn icon(mut self, icon: Arc<SvgDocument>) -> Self {
        self.icon = Some(IconRef(icon));
        self
    }

    /// The series name (shown in the legend).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The mark the series is drawn with.
    #[must_use]
    pub fn mark(&self) -> Mark {
        self.mark
    }

    /// The raw y values, as given.
    #[must_use]
    pub fn ys(&self) -> &[f64] {
        &self.ys
    }

    /// The raw x values, if explicit ones were given.
    #[must_use]
    pub fn xs(&self) -> Option<&[f64]> {
        self.xs.as_deref()
    }

    /// The color override, if any.
    #[must_use]
    pub fn color_override(&self) -> Option<Color> {
        self.color
    }

    /// The icon, if any.
    #[must_use]
    pub fn icon_document(&self) -> Option<&Arc<SvgDocument>> {
        self.icon.as_ref().map(|i| &i.0)
    }
}

/// A sanitized data point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DataPoint {
    /// Finite x value (the index for series without explicit x values).
    pub x: f64,
    /// Finite y value.
    pub y: f64,
    /// Index of the point in the caller's vectors.
    pub index: usize,
}

/// What sanitization removed from a series.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SanitizeReport {
    /// Pairs dropped because x or y was `NaN` or infinite.
    pub non_finite: usize,
    /// Values ignored because the x and y vectors had different lengths.
    pub length_mismatch: usize,
    /// Pairs ignored because the series exceeded
    /// [`ChartLimits::max_points_per_series`] (or, for bars,
    /// [`ChartLimits::max_categories`]).
    pub over_limit: usize,
    /// Number of finite points before LTTB downsampling, when it ran.
    pub downsampled_from: Option<usize>,
}

/// A series after sanitization.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CleanSeries {
    /// Finite points in input order.
    pub points: Vec<DataPoint>,
    /// What was removed.
    pub report: SanitizeReport,
}

impl CleanSeries {
    /// The smallest and largest finite y values, or `None` when empty.
    #[must_use]
    pub fn y_extent(&self) -> Option<(f64, f64)> {
        extent(self.points.iter().map(|p| p.y))
    }

    /// The smallest and largest finite x values, or `None` when empty.
    #[must_use]
    pub fn x_extent(&self) -> Option<(f64, f64)> {
        extent(self.points.iter().map(|p| p.x))
    }
}

/// Min and max of an iterator of finite values.
fn extent(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.fold(None, |acc, v| match acc {
        None => Some((v, v)),
        Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
    })
}

/// Sanitizes `series` under `limits` (see the module docs for the rules).
///
/// ```
/// use chart_flat::{ChartLimits, Series, data::sanitize};
///
/// let s = Series::line("t", vec![1.0, f64::NAN, 3.0, f64::INFINITY]);
/// let clean = sanitize(&s, &ChartLimits::default());
/// assert_eq!(clean.points.len(), 2);
/// assert_eq!(clean.report.non_finite, 2);
/// ```
#[must_use]
pub fn sanitize(series: &Series, limits: &ChartLimits) -> CleanSeries {
    // Without a cancel flag this cannot fail.
    sanitize_with_cancel(series, limits, None).unwrap_or_default()
}

/// [`sanitize`] with cooperative cancellation.
pub(crate) fn sanitize_with_cancel(
    series: &Series,
    limits: &ChartLimits,
    cancel: Option<&AtomicBool>,
) -> Result<CleanSeries, ChartError> {
    let mut report = SanitizeReport::default();
    let ys = series.ys.as_slice();
    let n = match &series.xs {
        Some(xs) => {
            let n = xs.len().min(ys.len());
            report.length_mismatch = xs.len().max(ys.len()) - n;
            n
        }
        None => ys.len(),
    };
    let cap = if series.mark == Mark::Bar {
        limits.max_categories.min(limits.max_points_per_series)
    } else {
        limits.max_points_per_series
    };
    let read = n.min(cap);
    report.over_limit = n - read;

    let mut points = Vec::with_capacity(read.min(limits.max_render_points.saturating_mul(4)));
    for (i, &y) in ys.iter().take(read).enumerate() {
        if i % CANCEL_POLL_POINTS == 0 && is_cancelled(cancel) {
            return Err(ChartError::Cancelled);
        }
        let x = match &series.xs {
            Some(xs) => xs.get(i).copied().unwrap_or(f64::NAN),
            None => i as f64,
        };
        if x.is_finite() && y.is_finite() {
            points.push(DataPoint { x, y, index: i });
        } else {
            report.non_finite += 1;
        }
    }

    let target = limits.max_render_points.max(3);
    if series.mark != Mark::Bar && points.len() > target {
        report.downsampled_from = Some(points.len());
        points = lttb(&points, target);
    }
    Ok(CleanSeries { points, report })
}

/// `true` when the flag is set.
pub(crate) fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// Largest-Triangle-Three-Buckets downsampling (Steinarsson, 2013).
///
/// Returns at most `threshold` points: the first and last points, and in
/// each of `threshold - 2` equal buckets the point forming the largest
/// triangle with the previous kept point and the next bucket's average.
/// Runs in linear time. Inputs with `threshold < 3` or no more points
/// than `threshold` are returned unchanged.
///
/// ```
/// use chart_flat::data::{DataPoint, lttb};
///
/// let pts: Vec<DataPoint> = (0..1000)
///     .map(|i| DataPoint { x: i as f64, y: (i as f64 * 0.1).sin(), index: i })
///     .collect();
/// let kept = lttb(&pts, 100);
/// assert_eq!(kept.len(), 100);
/// assert_eq!(kept[0].index, 0);
/// assert_eq!(kept[99].index, 999);
/// ```
#[must_use]
pub fn lttb(points: &[DataPoint], threshold: usize) -> Vec<DataPoint> {
    let n = points.len();
    if threshold < 3 || n <= threshold {
        return points.to_vec();
    }
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(threshold);
    out.push(first);
    let buckets = threshold - 2;
    // Interior points 1..n-1 split into `buckets` ranges.
    let interior = n - 2;
    let bounds = |b: usize| 1 + b * interior / buckets;
    let mut prev = first;
    for b in 0..buckets {
        let (start, end) = (bounds(b), bounds(b + 1));
        // Average of the next bucket (the last point for the final bucket).
        let next = if b + 1 < buckets {
            points.get(end..bounds(b + 2)).unwrap_or(&[])
        } else {
            std::slice::from_ref(&last)
        };
        let (ax, ay) = average(next).unwrap_or((last.x, last.y));
        let mut best: Option<(f64, DataPoint)> = None;
        for &p in points.get(start..end).unwrap_or(&[]) {
            // Twice the triangle area; the factor does not change the argmax.
            let area = ((prev.x - ax) * (p.y - prev.y) - (prev.x - p.x) * (ay - prev.y)).abs();
            if best.is_none_or(|(a, _)| area > a) {
                best = Some((area, p));
            }
        }
        if let Some((_, p)) = best {
            out.push(p);
            prev = p;
        }
    }
    out.push(last);
    out
}

/// Mean of a slice of points, computed with halves so finite inputs
/// cannot overflow.
fn average(points: &[DataPoint]) -> Option<(f64, f64)> {
    if points.is_empty() {
        return None;
    }
    let k = points.len() as f64;
    let (sx, sy) = points
        .iter()
        .fold((0.0, 0.0), |(sx, sy), p| (sx + p.x / k, sy + p.y / k));
    Some((sx, sy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatched_lengths_truncate() {
        let s = Series::line("a", vec![1.0, 2.0, 3.0]).with_x(vec![0.0, 1.0]);
        let c = sanitize(&s, &ChartLimits::default());
        assert_eq!(c.points.len(), 2);
        assert_eq!(c.report.length_mismatch, 1);
    }

    #[test]
    fn lttb_keeps_extremes() {
        let mut pts: Vec<DataPoint> = (0..500)
            .map(|i| DataPoint {
                x: i as f64,
                y: 0.0,
                index: i,
            })
            .collect();
        pts[250].y = 100.0;
        let kept = lttb(&pts, 20);
        assert!(kept.iter().any(|p| p.index == 250));
    }

    #[test]
    fn extreme_values_average_without_overflow() {
        let pts = [
            DataPoint {
                x: f64::MAX,
                y: f64::MAX,
                index: 0,
            },
            DataPoint {
                x: f64::MAX,
                y: f64::MAX,
                index: 1,
            },
        ];
        let (x, y) = average(&pts).unwrap();
        assert!(x.is_finite() && y.is_finite());
    }
}
